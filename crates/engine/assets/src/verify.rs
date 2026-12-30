//! Match a client archive to the exact bytes loaded by its consumers.
use crate::PackHash;
use sha1::{Digest, Sha1};
use std::{
    fs,
    io::{self, Read, Seek},
    path::Path,
};

/// Native runtime shared by a packaged host and its plugins. Change this
/// when their Rust types change, even if the client archive stays identical.
pub const PLUGIN_RUNTIME: &str = concat!(
    env!("CARGO_PKG_VERSION"),
    "/motion-channel-clock/cursor/observable/native-26.4"
);

/// Read the complete development release.
/// # Errors
/// Fails if the ZIP, its checksum and its companion index do not agree.
pub fn directory(dir: &Path) -> io::Result<(Vec<u8>, PackHash)> {
    let index = fs::read(dir.join("asset-lock.json"))?;
    let expected = fs::read_to_string(dir.join("forma.zip.sha1"))?
        .trim()
        .parse::<PackHash>()
        .map_err(io::Error::other)?;
    let actual = archive(&dir.join("forma.zip"), &index)?;
    if expected != actual {
        return Err(io::Error::other("pack hash mismatch"));
    }
    Ok((index, actual))
}
/// Verify the index marker and hash the same open archive.
/// # Errors
/// Reports missing, damaged or unrelated archives.
fn archive(path: &Path, index: &[u8]) -> io::Result<PackHash> {
    let mut file = fs::File::open(path)?;
    let mut hash = Sha1::new();
    let mut buffer = [0; 16384];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    file.rewind()?;
    let mut zip = zip::ZipArchive::new(file)?;
    let mut marker = String::new();
    zip.by_name("forma.index.sha1")?
        .take(41)
        .read_to_string(&mut marker)?;
    if marker != PackHash(Sha1::digest(index).into()).to_string() {
        return Err(io::Error::other("archive index mismatch"));
    }
    Ok(PackHash(hash.finalize().into()))
}

// Native libraries can be tens of MiB. Retain only the suffix that could
// begin a marker crossing a read boundary, including after a short read.
fn contains_marker<const N: usize>(mut input: impl Read, markers: [&[u8]; N]) -> io::Result<bool> {
    let overlap = markers
        .iter()
        .map(|s| s.len())
        .max()
        .unwrap_or(0)
        .saturating_sub(1);
    let finders = markers.map(memchr::memmem::Finder::new);
    let mut buffer = vec![0; 64 * 1024 + overlap];
    let mut retained = 0;
    loop {
        let n = match input.read(&mut buffer[retained..]) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            other => other?,
        };
        if n == 0 {
            return Ok(false);
        }
        let end = retained + n;
        if finders.iter().any(|f| f.find(&buffer[..end]).is_some()) {
            return Ok(true);
        }
        retained = overlap.min(end);
        buffer.copy_within(end - retained..end, 0);
    }
}

/// Check the role, index schema, native runtime and pack identity embedded by `packaged!`.
/// # Errors
/// Reports unreadable or mismatched libraries.
pub fn plugin(path: &Path, hash: PackHash, shared: bool) -> io::Result<()> {
    let role = if shared { "shared" } else { "indexed" };
    let marker = format!(
        "forma:bundle/{hash}/{role}/index-{}/{PLUGIN_RUNTIME}/",
        crate::INDEX_VERSION
    );
    if contains_marker(fs::File::open(path)?, [marker.as_bytes()])? {
        return Ok(());
    }
    Err(io::Error::other(format!(
        "mismatched plugin {}, expected {role} for runtime {PLUGIN_RUNTIME}, rebuild with `package`",
        path.display()
    )))
}

/// Check only the release directory. An unexpected library with a Forma
/// marker may belong to another deployment and is never removed automatically.
/// # Errors
/// Reports unplanned plugins or unreadable libraries before publication.
pub fn check_plugins(dir: &Path, expected: impl Fn(&Path) -> bool) -> io::Result<()> {
    let files = match fs::read_dir(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        r => r?,
    };
    for file in files {
        let path = file?.path();
        if !path.extension().is_some_and(|ext| {
            ["so", "dylib", "dll"]
                .iter()
                .any(|suffix| ext.eq_ignore_ascii_case(suffix))
        }) || expected(&path)
            || !path.is_file()
        {
            continue;
        }
        // Older releases advertised only the runtime service.
        if contains_marker(
            fs::File::open(&path)?,
            [b"forma:bundle/", b"forma:runtime/v"],
        )? {
            return Err(io::Error::other(format!(
                "unexpected Forma plugin {}, move it or choose a separate package directory",
                path.display()
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_markers_survive_short_reads_and_every_split_point() -> io::Result<()> {
        let markers: [&[u8]; 2] = [b"forma:bundle/", b"forma:runtime/v"];
        for needle in markers {
            for i in 0..=needle.len() {
                let first = &needle[..i];
                let rest = &needle[i..];
                assert!(contains_marker(first.chain(rest), markers)?);
                if i < needle.len() {
                    assert!(!contains_marker(first, markers)?);
                }
            }
        }
        let mut library = vec![0; 2 * 64 * 1024 + 7];
        library.extend_from_slice(markers[0]);
        assert!(contains_marker(library.as_slice(), markers)?);
        library.pop();
        assert!(!contains_marker(library.as_slice(), markers)?);
        Ok(())
    }
}
