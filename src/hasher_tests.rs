use super::*;

/// The guard must hash every short write exactly as gxhash does. The reference reads past each input too, but
/// only inside its own buffer, which is longer than the input.
#[test]
fn short_writes_hash_as_gxhash_does() {
    for len in 0..=40 {
        let buffer: Vec<u8> = (0..len + 16).map(|byte| byte as u8).collect();
        let mut guarded = GuardedHasher(GxHasher::default());
        let mut reference = GxHasher::default();

        guarded.write(&buffer[..len]);
        reference.write(&buffer[..len]);

        assert_eq!(guarded.finish(), reference.finish(), "write of {len} bytes");
    }
}

#[test]
fn integer_writes_hash_as_gxhash_does() {
    let mut guarded = GuardedHasher(GxHasher::default());
    let mut reference = GxHasher::default();

    guarded.write_u8(1);
    guarded.write_u32(2);
    guarded.write_u64(3);
    reference.write_u8(1);
    reference.write_u32(2);
    reference.write_u64(3);

    assert_eq!(guarded.finish(), reference.finish());
}
