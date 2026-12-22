use anyhow::{Context, Result, bail};
use asset_decrypter::{
    DECRYPTED_ASSET_EXTS, Decrypter, ENCRYPTED_ASSET_EXTS, FileType, HEADER_LENGTH, M4A_EXT, OGG_EXT, PNG_EXT,
    RPGM_HEADER, validate_content,
};
use clap::{Subcommand, ValueEnum};
use serde_json::{Value, from_str};
use std::{
    fs::{File, create_dir_all, read_dir, read_to_string, remove_file},
    io::{self, Read, Write, copy},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum AssetEngine {
    MV,
    MZ,
}

#[derive(Clone, Debug, Subcommand)]
pub enum AssetCommand {
    /// Encrypts .png/.ogg/.m4a assets. Requires `--engine` and `--key`
    ///
    /// .ogg => .rpgmvo/.ogg_
    ///
    /// .png => .rpgmvp/.png_
    ///
    /// .m4a => .rpgmvm/.m4a_
    Encrypt {
        /// Encryption key
        #[arg(short = 'e', long, value_name = "KEY")]
        key: String,

        /// Game engine - `mv` or `mz`. Required for encryption
        #[arg(short = 'E', long, value_name = "ENGINE")]
        engine: AssetEngine,

        /// File path (for single file processing). Its directory is the output unless `-o` is set
        #[arg(short, long, value_name = "FILE")]
        file: Option<PathBuf>,
    },

    /// Decrypts encrypted assets, deducing each file's key automatically
    ///
    /// .rpgmvo/.ogg_ => .ogg
    ///
    /// .rpgmvp/.png_ => .png
    ///
    /// .rpgmvm/.m4a_ => .m4a
    Decrypt {
        /// Encryption key. Not needed for decrypting, which reads the key from the files
        #[arg(short = 'e', long, value_name = "KEY")]
        key: Option<String>,

        /// File path (for single file processing). Its directory is the output unless `-o` is set
        #[arg(short, long, value_name = "FILE")]
        file: Option<PathBuf>,

        /// Overwrite output files that already exist. Without it, existing files are skipped
        #[arg(long)]
        force: bool,
    },

    /// Extracts the key from the `--file` argument. Works on System.json or an encrypted RPG Maker file only
    ExtractKey {
        /// File path to extract the key from
        #[arg(short, long, value_name = "FILE")]
        file: PathBuf,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AssetAction {
    Encrypt,
    Decrypt,
    ExtractKey,
}

/// Returns the `allowed` entry matching `path`'s extension, ignoring case. Canonical spelling, for matching against the extension constants.
pub fn matching_extension(path: &Path, allowed: &[&'static str]) -> Option<&'static str> {
    let extension = path.extension()?.to_str()?;
    allowed
        .iter()
        .copied()
        .find(|candidate| candidate.eq_ignore_ascii_case(extension))
}

// Two complete Ogg pages fit in 256 KiB; PNG/M4A need less, and a keyed run needs only 32 bytes.
const PREFIX_LENGTH: usize = 256 * 1024;

/// Creates `output` and fills it with `write`. On failure the partial file is removed, since a leftover would be
/// skipped as already existing on the next run.
fn create_with(output: &Path, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    // Temporary file creation is intentionally omitted
    let mut output_file = File::create(output)?;
    if let Err(error) = write(&mut output_file) {
        drop(output_file);
        let _ = remove_file(output);
        return Err(error);
    }
    Ok(())
}

struct Processor<'a> {
    decrypter: Decrypter,
    action: AssetAction,
    engine: AssetEngine,
    output_dir: &'a Path,
    input_dir: &'a Path,
    file: Option<&'a PathBuf>,
    global_key_set: bool,
    force: bool,
}

impl<'a> Processor<'a> {
    fn new(command: &'a AssetCommand, input_dir: &'a Path, output_dir: Option<&'a Path>) -> Result<Self> {
        let mut decrypter = Decrypter::new();
        let (action, key, engine, file, force) = match command {
            AssetCommand::Encrypt { key, engine, file } => {
                (AssetAction::Encrypt, Some(key.as_str()), *engine, file.as_ref(), false)
            }
            AssetCommand::Decrypt { key, file, force } => (
                AssetAction::Decrypt,
                key.as_deref(),
                AssetEngine::MV,
                file.as_ref(),
                *force,
            ),
            AssetCommand::ExtractKey { file } => (AssetAction::ExtractKey, None, AssetEngine::MV, Some(file), false),
        };

        if let Some(file) = file
            && !file.is_file()
        {
            bail!("--file argument expects file as its argument.");
        }

        if let Some(key) = key {
            decrypter.set_key_from_str(key)?;
        }

        let output_dir = match (output_dir, file) {
            (Some(dir), _) => dir,
            (None, Some(file)) => crate::parent_or_dot(file),
            (None, None) => input_dir,
        };

        Ok(Self {
            decrypter,
            action,
            engine,
            output_dir,
            input_dir,
            file,
            global_key_set: key.is_some(),
            force,
        })
    }

    /// `extension` must be the canonical spelling returned by [`matching_extension`].
    /// Returns `Ok(false)` if the file was skipped because its output already exists.
    fn process_file(&mut self, file: &Path, extension: &str) -> Result<bool> {
        let file_name = file.file_name().context("expected a file name")?;

        if self.action == AssetAction::Decrypt {
            // `extension` comes from `ENCRYPTED_ASSET_EXTS`, so it always has a file type.
            let file_type = FileType::try_from(extension).unwrap();
            let output = self
                .output_dir
                .join(file_name)
                .with_extension(file_type.decrypted_extension());
            if !self.force && output.exists() {
                return Ok(false);
            }

            let mut input = File::open(file)?;
            let mut prefix = if self.global_key_set {
                let mut buf = Vec::with_capacity(HEADER_LENGTH * 2);
                Read::by_ref(&mut input)
                    .take((HEADER_LENGTH * 2) as u64)
                    .read_to_end(&mut buf)?;
                buf
            } else {
                let buf = read_and_validate_prefix(&mut input, file_type)?;
                self.decrypter.set_key_from_content(&buf, file_type)?;
                buf
            };

            let decrypted = self.decrypter.decrypt_in_place(&mut prefix)?;

            // Without `--key` the key is derived from the same header this check reads, so it can only fail with `--key`.
            if self.global_key_set && file_type.check_plain(decrypted).is_err() {
                bail!(
                    "Decrypted {file_type} file has invalid signature. Check if you supplied correct key in `--key` \
                     argument."
                );
            }

            create_with(&output, |output_file| {
                output_file
                    .write_all(decrypted)
                    .and_then(|()| copy(&mut input, output_file).map(|_| ()))
            })?;
        } else {
            let file_type = match extension {
                PNG_EXT => FileType::Png,
                OGG_EXT => FileType::Ogg,
                M4A_EXT => FileType::M4a,
                _ => unreachable!(),
            };
            let new_extension = file_type.encrypted_extension(matches!(self.engine, AssetEngine::MZ));
            let output = self.output_dir.join(file_name).with_extension(new_extension);

            let mut input = File::open(file)?;
            let mut head = [0u8; HEADER_LENGTH];
            let mut head_len = 0;
            while head_len < HEADER_LENGTH {
                let read = input.read(&mut head[head_len..])?;
                if read == 0 {
                    break;
                }
                head_len += read;
            }

            self.decrypter.encrypt_in_place(&mut head[..head_len])?;
            create_with(&output, |output_file| {
                output_file
                    .write_all(RPGM_HEADER)
                    .and_then(|()| output_file.write_all(&head[..head_len]))
                    .and_then(|()| copy(&mut input, output_file).map(|_| ()))
            })?;
        }

        Ok(true)
    }

    fn extract_key(&mut self) -> Result<String> {
        let Some(file_path) = self.file else {
            bail!("--file argument is not specified.");
        };

        if file_path
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("System.json"))
        {
            let content = read_to_string(file_path)?;
            // Some editors prepend a BOM, which serde_json rejects.
            let system: Value = from_str(content.trim_start_matches('\u{feff}'))?;

            let Some(key) = system["encryptionKey"].as_str().filter(|key| !key.is_empty()) else {
                bail!("`encryptionKey` not found in System.json. The game is probably not encrypted.");
            };

            self.decrypter.set_key_from_str(key)?;
            Ok(key.to_owned())
        } else if let Some(extension) = matching_extension(file_path, ENCRYPTED_ASSET_EXTS) {
            // `extension` is one of `ENCRYPTED_ASSET_EXTS`, which all have a file type.
            let file_type = FileType::try_from(extension).unwrap();
            let prefix = read_and_validate_prefix(&mut File::open(file_path)?, file_type)?;
            let key = self.decrypter.set_key_from_content(&prefix, file_type)?;
            Ok(key.to_owned())
        } else {
            bail!("Key can be extracted only from `System.json` file or RPG Maker encrypted file.");
        }
    }

    fn process(&mut self) -> Result<()> {
        if self.action == AssetAction::ExtractKey {
            let key = self.extract_key()?;
            println!("Encryption key: {key}");
            return Ok(());
        }

        let allowed_extensions = if self.action == AssetAction::Encrypt {
            DECRYPTED_ASSET_EXTS
        } else {
            ENCRYPTED_ASSET_EXTS
        };

        if let Some(file) = self.file {
            let Some(extension) = matching_extension(file, allowed_extensions) else {
                bail!("{} has unsupported extension.", file.display());
            };

            create_dir_all(self.output_dir)?;
            if self
                .process_file(file, extension)
                .with_context(|| file.display().to_string())?
            {
                println!("Processed 1 file.");
            } else {
                println!("Skipped {}: already exists. Use --force to overwrite.", file.display());
            }
        } else {
            // Read the input first, so a mistyped path fails without creating an empty output folder
            let entries = read_dir(self.input_dir)?;
            create_dir_all(self.output_dir)?;

            let mut processed: usize = 0;
            let mut skipped: usize = 0;
            let mut failed: usize = 0;

            let mut paths = Vec::new();
            for entry in entries {
                match entry {
                    Ok(entry) => paths.push(entry.path()),
                    Err(error) => {
                        eprintln!("{}: {error}", self.input_dir.display());
                        failed += 1;
                    }
                }
            }
            paths.sort();

            for path in paths {
                if !path.is_file() {
                    continue;
                }
                let Some(extension) = matching_extension(&path, allowed_extensions) else {
                    continue;
                };

                // A single broken file shouldn't throw away the rest of the batch.
                match self.process_file(&path, extension) {
                    Ok(true) => processed += 1,
                    Ok(false) => skipped += 1,
                    Err(error) => {
                        eprintln!("{}: {error:#}", path.display());
                        failed += 1;
                    }
                }
            }

            println!("Processed {processed} file(s), skipped {skipped}.");

            if failed > 0 {
                bail!("{failed} file(s) failed to process.");
            }
        }

        Ok(())
    }
}

fn read_and_validate_prefix(file: &mut File, file_type: FileType) -> Result<Vec<u8>> {
    let file_len = file.metadata()?.len();
    let mut buf = Vec::with_capacity(file_len.min(PREFIX_LENGTH as u64) as usize);
    Read::by_ref(file).take(PREFIX_LENGTH as u64).read_to_end(&mut buf)?;
    if file_type != FileType::M4a || file_len <= PREFIX_LENGTH as u64 {
        validate_content(&buf, file_type)?;
    }
    Ok(buf)
}

/// Runs an `asset` subcommand. `input_dir` and `output_dir` are the top-level `-i`/`-o` values.
pub fn execute(command: &AssetCommand, input_dir: &Path, output_dir: Option<&Path>) -> Result<()> {
    Processor::new(command, input_dir, output_dir)?.process()
}

#[cfg(test)]
#[path = "asset_tests.rs"]
mod tests;
