//! Hash40, the hashing scheme ARCropolis uses to identify mods in workspace presets.
//!
//! Matches `smash-arc`'s implementation: `(len << 32) + crc32(bytes)`, computed over the
//! exact string with no case folding. ARCropolis keys presets with the hash of
//! `sd:/ultimate/mods/<folder name>`.

/// Computes the Hash40 of `s`.
pub fn hash40(s: &str) -> u64 {
    let bytes = s.as_bytes();
    let mut h = crc32fast::Hasher::new();
    h.update(bytes);
    ((bytes.len() as u64) << 32) + h.finalize() as u64
}

/// Hash40 ARCropolis stores in a preset for the mod folder `folder_name`.
pub fn arcropolis_mod_hash(folder_name: &str) -> u64 {
    hash40(&format!("sd:/ultimate/mods/{folder_name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_smash_arc_test_vector() {
        // Test vector from smash-arc 0.6.0 `hash40_path_string`.
        assert_eq!(hash40("fighter/mario/model/body/c00/model.numatb"), 0x29954022ed);
    }
}
