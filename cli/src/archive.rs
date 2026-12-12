#![allow(
    clippy::redundant_pub_crate,
    reason = "Explicit crate visibility documents the intended module boundary."
)]
use anyhow::{Context, Result, bail};
use clap::{
    Subcommand, ValueEnum,
    builder::{NonEmptyStringValueParser, PossibleValuesParser},
};
use encoding_rs::Encoding;
use rpgmad_lib::{ArchiveEntry, DecodeError, Engine, EntrySource, decrypt_alloc, encrypt};
use std::{
    borrow::Cow,
    collections::HashSet,
    ffi::OsStr,
    fs::{File, create_dir_all, read_dir, remove_file, rename, symlink_metadata},
    io::{self, BufRead, BufReader, BufWriter, Read, Seek, copy, stdin},
    path::{Path, PathBuf},
};
use walkdir::WalkDir;

const STANDARD_ENCRYPT_DIRS: &[&str] = &["audio", "data", "fonts", "graphics"];

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum ArchiveEngine {
    Xp,
    Vx,
    Vxace,
}

#[derive(Debug, Subcommand)]
pub enum ArchiveCommand {
    /// Decrypt an .rgss archive. Input is the `-i` path to the archive or a directory containing it; output is `-o`
    Decrypt {
        /// Files to decrypt, delimited by colon, e.g. "Data/Actors.rvdata2:Graphics/Animations/Animation1.png". Both `/` and `\` work.
        #[arg(short, long, value_name = "FILENAMES", value_delimiter = ':')]
        decrypt_files: Vec<String>,

        /// Encoding of the file names inside the archive. Entries invalid in it are skipped with a warning; try `shift_jis` for non-ASCII names.
        #[arg(long, value_name = "ENCODING", default_value = "utf-8", value_parser = parse_archive_encoding)]
        encoding: &'static Encoding,
    },

    /// Encrypt RPG Maker Data/Graphics assets to an archive. Input is `-i`; output is `-o`, a file or a directory
    Encrypt {
        /// Engine to produce proper archive
        #[arg(short, long, value_name = "ENGINE")]
        engine: ArchiveEngine,

        /// Directories to encrypt, separated by comma.
        #[arg(short = 'E', long, value_name = "ENCRYPT_DIRS", value_parser = PossibleValuesParser::new(STANDARD_ENCRYPT_DIRS.iter().copied()), value_delimiter = ',', default_value = "data,graphics")]
        encrypt_dirs: Vec<String>,

        /// Additional directories to encrypt outside the standard `encrypt_dirs` ones, separated by comma.
        // An empty name would pack the whole input folder, so it's rejected.
        #[arg(
            long,
            value_name = "ADDITIONAL_ENCRYPT_DIRS",
            value_delimiter = ',',
            value_parser = NonEmptyStringValueParser::new()
        )]
        additional_encrypt_dirs: Option<Vec<String>>,

        /// Encoding for the file names in the archive, e.g. `shift_jis` for Japanese XP/VX games.
        #[arg(long, value_name = "ENCODING", default_value = "utf-8", value_parser = parse_archive_encoding)]
        encoding: &'static Encoding,
    },
}

impl ArchiveEngine {
    const fn archive_name(self) -> &'static str {
        match self {
            Self::Xp => "Game.rgssad",
            Self::Vx => "Game.rgss2a",
            Self::Vxace => "Game.rgss3a",
        }
    }

    const fn library_engine(self) -> Engine {
        match self {
            Self::Xp | Self::Vx => Engine::Older,
            Self::Vxace => Engine::Vxace,
        }
    }
}

/// Accepts any WHATWG encoding label that `encoding_rs` can also encode to (so not UTF-16).
fn parse_archive_encoding(label: &str) -> Result<&'static Encoding, String> {
    Encoding::for_label(label.as_bytes())
        .filter(|encoding| encoding.output_encoding() == *encoding)
        .ok_or_else(|| format!("unsupported encoding `{label}`"))
}

/// Whether `path` stays inside whatever directory it is joined to.
fn is_contained(path: &str) -> bool {
    ArchiveEntry {
        path: path.as_bytes(),
        data: &[],
    }
    .path_components()
    .is_some()
}

/// Which command's printed text the shared extraction uses. Each keeps its own wording.
#[derive(Clone, Copy)]
pub(crate) enum Wording {
    /// `decrypt`.
    Archive,
    /// `read` and `json generate`.
    Read,
}

impl Wording {
    /// Warning for an entry whose name doesn't decode in `encoding`.
    fn skipped_entry(self, encoding: &'static Encoding, name: &[u8]) -> String {
        let name = String::from_utf8_lossy(name);

        match self {
            Self::Archive => format!(
                "Warning: skipped an entry, its name isn't valid {}: {name}",
                encoding.name()
            ),
            Self::Read => format!(
                "warning: skipped an archive entry, its name isn't valid {}: {name}",
                encoding.name()
            ),
        }
    }

    /// Context added to a failed write of `path`.
    fn write_error(self, path: &Path) -> String {
        match self {
            Self::Archive => format!("Failed to write {}", path.display()),
            Self::Read => path.display().to_string(),
        }
    }
}

/// `path` in lowercase, for matching without case. Unlike [`str::to_lowercase`], a `Σ` lowers the same wherever it is.
fn fold_case(path: &str) -> String {
    let mut folded = String::with_capacity(path.len());
    folded.extend(path.chars().flat_map(char::to_lowercase));
    folded
}

fn decode_error(err: DecodeError<anyhow::Error>) -> anyhow::Error {
    match err {
        DecodeError::Archive(err) => err.into(),
        DecodeError::Io(err) => err.into(),
        DecodeError::WorkspaceTooSmall => anyhow::anyhow!("Insufficient archive metadata workspace"),
        DecodeError::Visitor(err) => err,
    }
}

/// Writes the entries of `reader` under `output_dir` and returns how many were skipped for an undecodable name.
/// With `wanted` set, only the entries it names are written, and each one written is removed from it. `destination`
/// names the directory an entry must stay inside, for the error.
pub(crate) fn extract_entries<R: Read + Seek>(
    reader: &mut R,
    output_dir: &Path,
    encoding: &'static Encoding,
    mut wanted: Option<&mut HashSet<String>>,
    destination: &str,
    wording: Wording,
    input_archive: Option<&Path>,
) -> Result<usize> {
    let mut skipped: usize = 0;
    // Every entry is checked before the first write, so a bad one late in the archive leaves nothing behind.
    let mut planned: Vec<(usize, PathBuf)> = Vec::new();
    let mut index: usize = 0;

    decrypt_alloc(reader, |entry_path, _size, _payload| {
        let entry_index = index;
        index += 1;

        // Never write a mangled name: it could collide with another entry and overwrite it.
        let Some(decoded) = encoding.decode_without_bom_handling_and_without_replacement(entry_path) else {
            eprintln!("{}", wording.skipped_entry(encoding, entry_path));
            skipped += 1;
            return Ok(());
        };

        // Archives store paths with backslashes. Forward slashes work on every platform, including Windows.
        let path = if decoded.contains('\\') {
            Cow::Owned(decoded.replace('\\', "/"))
        } else {
            decoded
        };

        if let Some(wanted) = wanted.as_deref_mut()
            && !wanted.remove(&fold_case(&path))
        {
            return Ok(());
        }

        // The archive is untrusted: an absolute or `..` path would otherwise write outside `destination`.
        if !is_contained(&path) {
            bail!("Archive entry {path:?} points outside the {destination}.");
        }

        planned.push((entry_index, output_dir.join(&*path)));
        Ok(())
    })
    .map_err(decode_error)?;

    if planned.is_empty() {
        return Ok(skipped);
    }

    reader.rewind()?;
    let mut next = planned.into_iter().peekable();
    let mut index: usize = 0;
    let mut last_dir: Option<PathBuf> = None;

    decrypt_alloc(reader, |_entry_path, _size, payload| {
        let entry_index = index;
        index += 1;

        let Some(&(target_index, _)) = next.peek() else {
            return Ok(());
        };
        if target_index != entry_index {
            return Ok(());
        }
        let (_, output_file_path) = next.next().unwrap();

        let write_error = || wording.write_error(&output_file_path);
        // Reject any pre-existing symlink inside `output_dir` so extraction never writes outside it.
        if let Ok(rel) = output_file_path.strip_prefix(output_dir) {
            let mut probe = output_dir.to_path_buf();
            for component in rel.components() {
                probe.push(component);
                match symlink_metadata(&probe) {
                    Ok(meta) if meta.file_type().is_symlink() => {
                        return Err(io::Error::other("it passes through a symlink")).with_context(write_error);
                    }
                    Ok(_) => {}
                    Err(err) if err.kind() == io::ErrorKind::NotFound => break,
                    Err(err) => return Err(err).with_context(write_error),
                }
            }
        }

        // Entries come folder by folder, so creating each parent once is enough.
        if let Some(parent) = output_file_path.parent()
            && last_dir.as_deref() != Some(parent)
        {
            create_dir_all(parent).with_context(write_error)?;
            last_dir = Some(parent.to_path_buf());
        }

        // Content is copied straight from the archive, so only one buffer's worth is in memory at a time.
        let mut output = match File::create_new(&output_file_path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                if let Some(archive) = input_archive
                    && output_file_path.canonicalize().is_ok_and(|target| target == archive)
                {
                    return Err(io::Error::other("it would overwrite the archive itself")).with_context(write_error);
                }
                if symlink_metadata(&output_file_path).is_ok_and(|meta| meta.file_type().is_symlink()) {
                    return Err(io::Error::other("it is a symlink")).with_context(write_error);
                }
                File::create(&output_file_path).with_context(write_error)?
            }
            Err(error) => return Err(error).with_context(write_error),
        };
        if let Err(error) = copy(&mut BufReader::with_capacity(1 << 16, payload), &mut output) {
            drop(output);
            let _ = remove_file(&output_file_path);
            return Err(error).with_context(write_error);
        }
        Ok(())
    })
    .map_err(decode_error)?;

    Ok(skipped)
}

/// Whether `path` has an RPG Maker archive extension (`rgssad`, `rgss2a`, `rgss3a`). Case is ignored, as on Windows.
fn is_archive(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|ext| Engine::from_extension(ext).is_some())
}

/// Picks the archive in `dir`: the first by name. Warns when there are several.
fn find_archive(dir: &Path) -> Result<PathBuf> {
    let mut archives: Vec<PathBuf> = read_dir(dir)
        .with_context(|| format!("{} is neither an .rgss archive nor a directory.", dir.display()))?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| is_archive(path))
        .collect();

    // read_dir order is unspecified, sort so that the same directory always picks the same archive.
    archives.sort();

    if archives.len() > 1 {
        let names: Vec<_> = archives
            .iter()
            .filter_map(|path| path.file_name())
            .map(|name| name.to_string_lossy())
            .collect();

        eprintln!(
            "Warning: found multiple archives ({}). To pick another one, pass it to --input-dir.",
            names.join(", ")
        );
    }

    archives
        .into_iter()
        .next()
        .context("No .rgss archive found in the directory.")
}

fn execute_decrypt(
    mut input_path: PathBuf,
    output_path: Option<PathBuf>,
    wanted_files: HashSet<String>,
    encoding: &'static Encoding,
) -> Result<()> {
    if !input_path.exists() {
        bail!("Input path does not exist.");
    }

    let output_path = output_path.unwrap_or_else(|| {
        if input_path.is_file() {
            // A bare file name has an empty parent, which is not a usable directory.
            input_path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf()
        } else {
            input_path.clone()
        }
    });

    // A folder input: look for the archive inside it
    if !is_archive(&input_path) {
        input_path = find_archive(&input_path)?;
        println!("Using archive: {}", input_path.display());
    }

    // Created only once an archive is known, so a failed run leaves no empty folder behind.
    create_dir_all(&output_path)?;

    let mut archive = BufReader::new(File::open(&input_path)?);
    let input_archive = input_path.canonicalize()?;

    // Names match without case, as on Windows, and `\` works as a separator.
    let mut wanted_files: HashSet<String> = wanted_files
        .into_iter()
        .map(|file| fold_case(&file.replace('\\', "/")))
        .collect();
    let selecting = !wanted_files.is_empty();

    let skipped = extract_entries(
        &mut archive,
        &output_path,
        encoding,
        selecting.then_some(&mut wanted_files),
        "output directory",
        Wording::Archive,
        Some(&input_archive),
    )?;

    for missing in &wanted_files {
        eprintln!("{missing} was not found in the archive.");
    }

    if skipped > 0 {
        eprintln!(
            "Warning: {skipped} entries were skipped because their names aren't valid {}. Run again with a different \
             `--encoding`, e.g. `--encoding shift_jis`.",
            encoding.name()
        );
    }

    Ok(())
}

/// A file to store in the archive. Its content is read while the archive is written, not up front.
struct ArchiveFile {
    /// Path as stored in the archive, already encoded.
    archive_path: Vec<u8>,
    disk_path: PathBuf,
    size: usize,
}

impl EntrySource for ArchiveFile {
    fn path(&self) -> &[u8] {
        &self.archive_path
    }

    fn size(&self) -> usize {
        self.size
    }

    fn open(&self) -> io::Result<impl rpgmad_lib::io::Read> {
        let file = File::open(&self.disk_path).map_err(|error| name_error("open", &self.disk_path, &error))?;

        Ok(SourceReader {
            file,
            path: &self.disk_path,
            remaining: self.size,
        })
    }
}

/// Puts the file's name into an error, which would otherwise only name the archive.
fn name_error(action: &str, path: &Path, error: &io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("Failed to {action} {}: {error}", path.display()))
}

/// Content of a file being stored. The library only knows it as a stream, so failures are named here.
struct SourceReader<'a, R: Read> {
    file: R,
    path: &'a Path,
    /// Bytes left of the size the file was listed with.
    remaining: usize,
}

impl<R: Read> Read for SourceReader<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self
            .file
            .read(buffer)
            .map_err(|error| name_error("read", self.path, &error))?;
        let ended_early = count == 0 && self.remaining != 0 && !buffer.is_empty();

        match self.remaining.checked_sub(count) {
            Some(remaining) if !ended_early => {
                self.remaining = remaining;
                Ok(count)
            }
            _ => Err(io::Error::other(format!(
                "{} changed size while it was being packed.",
                self.path.display()
            ))),
        }
    }
}

/// Streams `files` into a new archive at `path`, reading each file's content from disk as it goes.
fn write_archive(path: impl AsRef<Path>, files: &[ArchiveFile], engine: Engine) -> Result<()> {
    let mut writer = BufWriter::new(File::create(path)?);
    encrypt(files, engine, &mut writer)?;
    // Sync before the caller renames over the old archive, or a power cut can leave the new one empty.
    writer
        .into_inner()
        .map_err(std::io::IntoInnerError::into_error)?
        .sync_all()?;
    Ok(())
}

/// Lists the files of `encrypt_dirs` (under `input_path`) to store in the archive at `output_file`.
fn collect_files<'a>(
    input_path: &Path,
    output_file: &Path,
    encrypt_dirs: impl Iterator<Item = &'a String>,
    encoding: &'static Encoding,
) -> Result<Vec<ArchiveFile>> {
    let mut files: Vec<ArchiveFile> = Vec::with_capacity(128);
    let mut walked_dirs: HashSet<PathBuf> = HashSet::new();
    let mut added_paths: HashSet<Vec<u8>> = HashSet::new();
    // Resolved, so that the old archive is recognized however its path is spelled.
    let old_archive = output_file.canonicalize().ok();

    for dir in encrypt_dirs {
        // Standard dir names are capitalized; others are used as typed.
        let mut dir_name = dir.clone();
        if STANDARD_ENCRYPT_DIRS.contains(&dir.as_str()) {
            dir_name[..1].make_ascii_uppercase();
        }

        let exact = input_path.join(&dir_name);
        let subdir = if exact.is_dir() {
            exact
        } else if let Some(found) = crate::existing_dir_ignoring_case(input_path, &dir_name) {
            found
        } else {
            println!("{} is not a directory. It won't be encrypted.", exact.display());
            continue;
        };

        // Listed twice (e.g. `-E data` and `--additional-encrypt-dirs data` on Windows), its files would go into the
        // archive twice under different cases.
        if !walked_dirs.insert(subdir.canonicalize()?) {
            continue;
        }

        // Follow symlinks, otherwise linked assets would be skipped without any warning.
        for entry in WalkDir::new(&subdir).follow_links(true).sort_by_file_name() {
            let entry = entry?;

            if !entry.file_type().is_file() {
                continue;
            }

            let path = entry.path();

            // Walking `.` reaches the old archive, which must not be packed into the new one.
            if let Some(old_archive) = &old_archive
                && (entry.path_is_symlink() || path.file_name() == old_archive.file_name())
                && path.canonicalize()? == *old_archive
            {
                continue;
            }

            // An absolute folder or `..` given to `--additional-encrypt-dirs` is not under `input_path`.
            let relative_path = path
                .strip_prefix(input_path)
                .ok()
                .filter(|rel| {
                    !rel.components()
                        .any(|component| matches!(component, std::path::Component::ParentDir))
                })
                .with_context(|| format!("{} is outside the input directory.", path.display()))?;

            // RPG Maker archives use backslashes.
            let archive_path = relative_path
                .to_str()
                .with_context(|| format!("{} is not valid Unicode.", path.display()))?
                .replace('/', "\\");

            let (encoded_path, _, unmappable) = encoding.encode(&archive_path);

            if unmappable {
                bail!(
                    "{} can't be represented in {}. Pick another `--encoding`.",
                    path.display(),
                    encoding.name()
                );
            }

            // The same file can be reached through two listed folders, e.g. `graphics` and `Graphics/Pictures`.
            let stored_path = encoded_path.into_owned();
            if !added_paths.insert(stored_path.clone()) {
                continue;
            }

            // Only the size is needed now, the content is streamed into the archive later.
            let size = usize::try_from(
                entry
                    .metadata()
                    .with_context(|| format!("Failed to read {}", path.display()))?
                    .len(),
            )?;
            files.push(ArchiveFile {
                archive_path: stored_path,
                disk_path: path.to_path_buf(),
                size,
            });
        }
    }

    Ok(files)
}

fn execute_encrypt<'a>(
    input_path: &Path,
    output_path: Option<&Path>,
    engine: ArchiveEngine,
    encrypt_dirs: impl Iterator<Item = &'a String>,
    encoding: &'static Encoding,
    mut confirmation: impl BufRead,
) -> Result<()> {
    if !input_path.exists() {
        bail!("Input path does not exist.");
    }

    let archive_name = engine.archive_name();

    let output_file = match output_path {
        Some(path)
            if !path.is_dir()
                && !path
                    .as_os_str()
                    .as_encoded_bytes()
                    .last()
                    .is_some_and(|&b| b == b'/' || b == b'\\')
                && is_archive(path) =>
        {
            path.to_path_buf()
        }
        Some(path) => path.join(archive_name),
        None => input_path.join(archive_name),
    };

    if output_file.exists() {
        let filename = output_file.file_name().unwrap();
        let mut input = String::with_capacity(4);

        println!(
            "{} already exists. Overwrite it? Input 'Y' to continue.",
            filename.display()
        );
        confirmation.read_line(&mut input)?;

        if input.trim_end() != "Y" {
            bail!("{} was not overwritten.", filename.display());
        }
    }

    let files = collect_files(input_path, &output_file, encrypt_dirs, encoding)?;

    if files.is_empty() {
        bail!("No valid directories found (Data, Graphics). Nothing to encrypt.");
    }

    if let Some(parent) = output_file.parent() {
        create_dir_all(parent)?;
    }

    // Write beside the target and rename it over, so a failed write can't leave the old archive cut short.
    let mut temp_file = output_file.as_os_str().to_owned();
    temp_file.push(".tmp");

    let result = write_archive(&temp_file, &files, engine.library_engine())
        .and_then(|()| rename(&temp_file, &output_file).map_err(Into::into));
    if result.is_err() {
        // Don't leave a half-written archive, or a complete one that couldn't be renamed, behind.
        let _ = remove_file(&temp_file);
    }
    result
}

/// Runs an `archive` subcommand. `input_dir` and `output_dir` are the top-level `-i`/`-o` values.
pub fn execute(command: &ArchiveCommand, input_dir: &Path, output_dir: Option<&Path>) -> Result<()> {
    match command {
        ArchiveCommand::Decrypt {
            decrypt_files,
            encoding,
        } => execute_decrypt(
            input_dir.to_path_buf(),
            output_dir.map(Path::to_path_buf),
            decrypt_files.iter().cloned().collect(),
            encoding,
        ),

        ArchiveCommand::Encrypt {
            engine,
            encrypt_dirs,
            additional_encrypt_dirs,
            encoding,
        } => execute_encrypt(
            input_dir,
            output_dir,
            *engine,
            encrypt_dirs.iter().chain(additional_encrypt_dirs.iter().flatten()),
            encoding,
            stdin().lock(),
        ),
    }
}

#[cfg(test)]
#[path = "archive_tests.rs"]
pub(crate) mod tests;
