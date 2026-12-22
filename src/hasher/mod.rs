//! The hash maps and sets this crate uses.
//!
//! With the `gxhash` feature, every hasher is a [`GuardedHasher`]. gxhash 3.5.0 reads a whole 16-byte vector for an input
//! shorter than 16 bytes, so for an input near the end of its allocation the read runs past the end of the input. The
//! guard copies such a write into a 16-byte buffer first, so the read stays inside it. gxhash masks the bytes past the
//! input, so the hash values don't change.
//!
//! [`content_hash`](crate::content_hash) fingerprints file contents, the same on every CPU and feature set.
//!
//! ```
//! use rvpacker_txt_rs_lib::{DuplicateMode, content_hash};
//!
//! let hash = content_hash(DuplicateMode::Allow, b"data");
//! assert_eq!(hash, content_hash(DuplicateMode::Allow, b"data"));
//! assert_ne!(hash, content_hash(DuplicateMode::Remove, b"data"));
//! ```

#[cfg(feature = "gxhash")]
use gxhash::{GxBuildHasher, GxHasher};
#[cfg(feature = "gxhash")]
use std::hash::{BuildHasher, Hasher};

/// A [`GxHasher`] whose short writes can't be over-read. See the [module docs](self).
#[cfg(feature = "gxhash")]
#[derive(Clone, Debug)]
pub struct GuardedHasher(GxHasher);

/// Passes integer writes to gxhash's own methods, which load the value into a whole vector, so none can be over-read.
/// `write_usize`/`write_isize` have none there, and take the guarded [`Hasher::write`] by default.
#[cfg(feature = "gxhash")]
macro_rules! forward {
    ($($method:ident($kind:ty)),* $(,)?) => {
        $(
            #[inline]
            fn $method(&mut self, value: $kind) {
                self.0.$method(value);
            }
        )*
    };
}

#[cfg(feature = "gxhash")]
impl Hasher for GuardedHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0.finish()
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        if bytes.len() < 16 {
            let mut buffer = [0u8; 16];
            buffer[..bytes.len()].copy_from_slice(bytes);
            // Copying into a 16-byte buffer prevents out-of-allocation page faults and MSan uninit reads, though
            // passing `&buffer[..bytes.len()]` remains a known upstream `gxhash` 3.5.0 slice-provenance issue under
            // Miri/strict borrow checkers.
            self.0.write(&buffer[..bytes.len()]);
        } else {
            self.0.write(bytes);
        }
    }

    forward! {
        write_u8(u8), write_u16(u16), write_u32(u32), write_u64(u64), write_u128(u128),
        write_i8(i8), write_i16(i16), write_i32(i32), write_i64(i64), write_i128(i128),
    }
}

/// The [`BuildHasher`] for `GuardedHasher`s, fixed-seeded (the `deterministic` feature of `gxhash`), so hashes are the same on every run.
#[cfg(feature = "gxhash")]
#[derive(Clone, Debug, Default)]
pub struct FastBuildHasher(GxBuildHasher);

#[cfg(feature = "gxhash")]
impl BuildHasher for FastBuildHasher {
    type Hasher = GuardedHasher;

    #[inline]
    fn build_hasher(&self) -> GuardedHasher {
        GuardedHasher(self.0.build_hasher())
    }
}

/// Under fuzzing, rapidhash with its fixed seed: a random seed per map sends the same input down different paths, which
/// hides from the fuzzer which input found new code.
#[cfg(all(fuzzing, not(feature = "gxhash")))]
#[derive(Clone, Copy, Debug)]
pub struct FastBuildHasher(rapidhash::fast::SeedableState<'static>);

#[cfg(all(fuzzing, not(feature = "gxhash")))]
impl Default for FastBuildHasher {
    fn default() -> Self {
        Self(rapidhash::fast::SeedableState::fixed())
    }
}

#[cfg(all(fuzzing, not(feature = "gxhash")))]
impl std::hash::BuildHasher for FastBuildHasher {
    type Hasher = rapidhash::fast::RapidHasher<'static>;

    #[inline]
    fn build_hasher(&self) -> Self::Hasher {
        self.0.build_hasher()
    }
}

/// A [`std::collections::HashMap`] hashed with [`FastBuildHasher`].
#[cfg(any(feature = "gxhash", fuzzing))]
pub type HashMap<K, V> = std::collections::HashMap<K, V, FastBuildHasher>;

/// A [`std::collections::HashSet`] hashed with [`FastBuildHasher`].
#[cfg(any(feature = "gxhash", fuzzing))]
pub type HashSet<K> = std::collections::HashSet<K, FastBuildHasher>;

/// Constructors for [`HashMap`], matching the ones `rapidhash` provides.
#[cfg(any(feature = "gxhash", fuzzing))]
pub trait HashMapExt {
    /// An empty map.
    fn new() -> Self;
    /// An empty map with room for `capacity` entries.
    fn with_capacity(capacity: usize) -> Self;
}

#[cfg(any(feature = "gxhash", fuzzing))]
// Only the default-hasher map has these constructors, so the impl stays on it.
#[allow(clippy::implicit_hasher)]
impl<K, V> HashMapExt for HashMap<K, V> {
    fn new() -> Self {
        Self::default()
    }

    fn with_capacity(capacity: usize) -> Self {
        Self::with_capacity_and_hasher(capacity, FastBuildHasher::default())
    }
}

/// Constructors for [`HashSet`], matching the ones `rapidhash` provides.
#[cfg(any(feature = "gxhash", fuzzing))]
pub trait HashSetExt {
    /// An empty set.
    fn new() -> Self;
    /// An empty set with room for `capacity` entries.
    fn with_capacity(capacity: usize) -> Self;
}

#[cfg(any(feature = "gxhash", fuzzing))]
// Only the default-hasher set has these constructors, so the impl stays on it.
#[allow(clippy::implicit_hasher)]
impl<K> HashSetExt for HashSet<K> {
    fn new() -> Self {
        Self::default()
    }

    fn with_capacity(capacity: usize) -> Self {
        Self::with_capacity_and_hasher(capacity, FastBuildHasher::default())
    }
}

#[cfg(not(any(feature = "gxhash", fuzzing)))]
pub use rapidhash::{
    HashMapExt, HashSetExt, RapidHashMap as HashMap, RapidHashSet as HashSet, fast::RandomState as FastBuildHasher,
};

#[cfg(all(test, feature = "gxhash"))]
mod tests;
