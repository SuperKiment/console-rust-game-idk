//! Carte explorée persistée : un fichier par monde (seed) dans `<dossier de config>/maps/`.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use idk_shared::content::Biome;
use idk_shared::geo::ChunkPos;
use serde::{Deserialize, Serialize};

const VERSION: u32 = 1;

/// Format disque (postcard). `version` doit rester le premier champ.
#[derive(Serialize, Deserialize)]
struct MapFile {
    version: u32,
    chunks: Vec<(ChunkPos, Biome)>,
}

/// `<dossier de config>/maps/<seed en hex sur 16 chiffres>.bin`.
pub fn path(seed: u64) -> PathBuf {
    let dir = crate::config::path().parent().map(Path::to_path_buf).unwrap_or_default();
    dir.join("maps").join(format!("{seed:016x}.bin"))
}

/// `Ok(None)` si aucune carte n'existe pour cette seed.
pub fn load(seed: u64) -> io::Result<Option<HashMap<ChunkPos, Biome>>> {
    load_from(&path(seed))
}

pub fn save(seed: u64, explored: &HashMap<ChunkPos, Biome>) -> io::Result<()> {
    save_to(&path(seed), explored)
}

fn load_from(path: &Path) -> io::Result<Option<HashMap<ChunkPos, Biome>>> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let file: MapFile =
        postcard::from_bytes(&bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if file.version != VERSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unsupported map version {}", file.version),
        ));
    }
    Ok(Some(file.chunks.into_iter().collect()))
}

/// Écriture atomique : fichier `.tmp` voisin puis `rename`.
fn save_to(path: &Path, explored: &HashMap<ChunkPos, Biome>) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let file = MapFile { version: VERSION, chunks: explored.iter().map(|(p, b)| (*p, *b)).collect() };
    let bytes = postcard::to_stdvec(&file).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Dossier temporaire propre au test (retiré en fin de test).
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("idk-mapfile-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Self(dir)
        }

        fn file(&self) -> PathBuf {
            self.0.join("maps").join("0000000000000001.bin")
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn path_is_hex_16() {
        let p = path(0xAB);
        assert_eq!(p.file_name().unwrap(), "00000000000000ab.bin");
        assert_eq!(p.parent().unwrap().file_name().unwrap(), "maps");
    }

    #[test]
    fn roundtrip() {
        let t = TempDir::new("roundtrip");
        let map: HashMap<ChunkPos, Biome> = [
            (ChunkPos::new(0, 0), Biome::Plains),
            (ChunkPos::new(-3, 7), Biome::Forest),
            (ChunkPos::new(100, -100), Biome::Plains),
        ]
        .into();
        save_to(&t.file(), &map).unwrap();
        assert!(!t.file().with_extension("tmp").exists(), "tmp renommé");
        assert_eq!(load_from(&t.file()).unwrap(), Some(map));
    }

    #[test]
    fn missing_file_is_none() {
        let t = TempDir::new("missing");
        assert_eq!(load_from(&t.file()).unwrap(), None);
    }

    #[test]
    fn garbage_is_error() {
        let t = TempDir::new("garbage");
        std::fs::create_dir_all(t.file().parent().unwrap()).unwrap();
        std::fs::write(t.file(), [0xFF; 37]).unwrap();
        assert!(load_from(&t.file()).is_err());
    }

    #[test]
    fn unknown_version_is_error() {
        let t = TempDir::new("version");
        std::fs::create_dir_all(t.file().parent().unwrap()).unwrap();
        let bytes = postcard::to_stdvec(&MapFile { version: 2, chunks: Vec::new() }).unwrap();
        std::fs::write(t.file(), bytes).unwrap();
        assert!(load_from(&t.file()).is_err());
    }
}
