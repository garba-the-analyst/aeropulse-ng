//! File-integrity manifests: tamper/corruption detection for models,
//! knowledge bases and configuration.
//!
//! A manifest maps relative paths to SHA-256 digests. It is created at
//! install/update time on a trusted machine and re-verified at boot and
//! periodically. A mismatch does NOT stop the surveillance engine; it marks
//! the owning layer `Degraded` and tells the operator which file changed.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::sha256::{hex, Sha256};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub files: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntegrityReport {
    pub ok: bool,
    pub checked: usize,
    pub missing: Vec<String>,
    pub modified: Vec<String>,
    pub unexpected: Vec<String>,
}

impl IntegrityReport {
    pub fn summary(&self) -> String {
        if self.ok {
            return format!("{} files verified", self.checked);
        }
        format!(
            "{} missing, {} modified, {} unexpected (of {} checked)",
            self.missing.len(),
            self.modified.len(),
            self.unexpected.len(),
            self.checked
        )
    }
}

pub fn hash_file(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let p = entry?.path();
        if p.is_dir() {
            walk(root, &p, out)?;
        } else if p.is_file() {
            out.push(p);
        }
    }
    Ok(())
}

fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

impl Manifest {
    /// Hashes every file under `dir` (excluding the manifest file itself).
    pub fn build(dir: &Path) -> std::io::Result<Self> {
        let mut paths = Vec::new();
        walk(dir, dir, &mut paths)?;
        let mut files = BTreeMap::new();
        for p in paths {
            let r = rel(dir, &p);
            if r == "MANIFEST.json" {
                continue;
            }
            files.insert(r, hash_file(&p)?);
        }
        Ok(Self { files })
    }

    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        let s = serde_json::to_string_pretty(self).map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        std::fs::write(dir.join("MANIFEST.json"), s)
    }

    pub fn load(dir: &Path) -> std::io::Result<Self> {
        let s = std::fs::read_to_string(dir.join("MANIFEST.json"))?;
        serde_json::from_str(&s).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
    }

    /// Re-hashes `dir` and compares against this manifest.
    pub fn verify(&self, dir: &Path) -> IntegrityReport {
        let mut rep = IntegrityReport::default();
        for (name, want) in &self.files {
            rep.checked += 1;
            match hash_file(&dir.join(name)) {
                Ok(got) if &got == want => {}
                Ok(_) => rep.modified.push(name.clone()),
                Err(_) => rep.missing.push(name.clone()),
            }
        }
        if let Ok(now) = Manifest::build(dir) {
            for name in now.files.keys() {
                if !self.files.contains_key(name) {
                    rep.unexpected.push(name.clone());
                }
            }
        }
        rep.ok = rep.missing.is_empty() && rep.modified.is_empty() && rep.unexpected.is_empty();
        rep
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ap-integ-{}-{}", std::process::id(), n));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sub")).unwrap();
        d
    }

    #[test]
    fn detects_modified_missing_and_unexpected() {
        let d = tmpdir("a");
        std::fs::write(d.join("model.gguf"), b"weights").unwrap();
        std::fs::write(d.join("sub/kb.db"), b"kb").unwrap();
        let m = Manifest::build(&d).unwrap();
        m.save(&d).unwrap();
        assert!(Manifest::load(&d).unwrap().verify(&d).ok);

        std::fs::write(d.join("model.gguf"), b"tampered").unwrap();
        std::fs::remove_file(d.join("sub/kb.db")).unwrap();
        std::fs::write(d.join("extra.bin"), b"x").unwrap();
        let r = m.verify(&d);
        assert!(!r.ok);
        assert_eq!(r.modified, vec!["model.gguf"]);
        assert_eq!(r.missing, vec!["sub/kb.db"]);
        assert_eq!(r.unexpected, vec!["extra.bin"]);
        assert!(r.summary().contains("1 missing"));
    }
}
