// herdr-fork: the named-caller registry: tokens stored only as sha256, each bound to one pane's access binding or, for a host-prompt caller (the waker), to none; a registry file that group or others can write, or that another user owns, is refused. Unofficial stopgap; see FORK.md.
//! Named callers for `access.caller.*`. A caller's token is shown once, when it
//! is minted; only its sha256 is kept, in memory and in the registry file.
//! Nothing here prints, logs or formats a token.

use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::policy::{valid_caller_name, AccessBindingId};

type TokenHash = [u8; 32];

/// Where the registry lives: next to the session's other state.
pub(crate) fn registry_path() -> PathBuf {
    crate::session::data_dir().join("access-callers.json")
}

#[derive(Clone, PartialEq, Eq)]
struct Entry {
    name: String,
    binding: AccessBindingId,
    hash: TokenHash,
}

/// A host-prompt caller: no binding, one token for the host.
#[derive(Clone, PartialEq, Eq)]
struct HostEntry {
    name: String,
    hash: TokenHash,
}

#[derive(Clone, PartialEq, Eq, Default)]
pub(crate) struct CallerRegistry {
    entries: Vec<Entry>,
    host_prompt: Vec<HostEntry>,
}

// Not derived: keep even the hashes out of any log line.
impl std::fmt::Debug for CallerRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallerRegistry")
            .field("callers", &(self.entries.len() + self.host_prompt.len()))
            .finish()
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct FileFormat {
    callers: Vec<FileEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    host_prompt: Vec<FileHostEntry>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct FileEntry {
    name: String,
    binding: AccessBindingId,
    token_sha256: String,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct FileHostEntry {
    name: String,
    token_sha256: String,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

fn hash_token(token: &str) -> TokenHash {
    Sha256::digest(token.as_bytes()).into()
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn unhex_hash(text: &str) -> Option<TokenHash> {
    if text.len() != 64 || !text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// Compare two hashes without stopping at the first difference.
fn ct_eq(a: &TokenHash, b: &TokenHash) -> bool {
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    std::hint::black_box(diff) == 0
}

/// Flush a directory's entries to disk. A directory can't be opened on every
/// platform, so one that doesn't open is skipped; one that opens must sync.
fn sync_dir(dir: &Path) -> io::Result<()> {
    match std::fs::File::open(dir) {
        Ok(handle) => handle.sync_all(),
        Err(err) => {
            tracing::debug!(%err, dir = %dir.display(), "could not open the caller registry directory to sync it");
            Ok(())
        }
    }
}

fn mint_token() -> io::Result<String> {
    Ok(hex(&crate::platform::random_secret()?))
}

impl CallerRegistry {
    /// A missing file is an empty registry; an unreadable or malformed one is
    /// an error (its text is never put in the message).
    pub(crate) fn load(path: &Path) -> io::Result<Self> {
        Self::load_checked(path, crate::platform::is_owned_by_other_user)
    }

    /// `load`, with the owner check supplied so a test can stand in for a
    /// file that another user owns.
    fn load_checked(
        path: &Path,
        owned_by_other_user: impl Fn(&std::fs::File) -> io::Result<bool>,
    ) -> io::Result<Self> {
        use io::Read as _;

        let mut file = match std::fs::File::open(path) {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(err) => return Err(err),
        };
        // Whoever can write this file can mint callers. Fail closed, and say why.
        if crate::platform::is_writable_by_others(&file)? {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "caller registry {} is writable by group or others; run chmod 600 on it",
                    path.display()
                ),
            ));
        }
        // So can whoever owns it, and the owner's mode bits are theirs to set.
        if owned_by_other_user(&file)? {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "caller registry {} is not owned by the user running herdr",
                    path.display()
                ),
            ));
        }
        let mut text = String::new();
        file.read_to_string(&mut text)?;
        let file: FileFormat = serde_json::from_str(&text)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "malformed caller registry"))?;
        let mut registry = Self::default();
        for entry in file.callers {
            let hash = unhex_hash(&entry.token_sha256).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "malformed caller registry entry",
                )
            })?;
            if !valid_caller_name(&entry.name) || registry.position(&entry.name).is_some() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "malformed caller registry entry",
                ));
            }
            registry.entries.push(Entry {
                name: entry.name,
                binding: entry.binding,
                hash,
            });
        }
        for entry in file.host_prompt {
            let hash = unhex_hash(&entry.token_sha256).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "malformed caller registry entry",
                )
            })?;
            if !valid_caller_name(&entry.name) || registry.name_taken(&entry.name) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "malformed caller registry entry",
                ));
            }
            registry.host_prompt.push(HostEntry {
                name: entry.name,
                hash,
            });
        }
        Ok(registry)
    }

    /// Write to a 0600 temp file in the same directory, then rename over `path`.
    pub(crate) fn save(&self, path: &Path) -> io::Result<()> {
        let file = FileFormat {
            callers: self
                .entries
                .iter()
                .map(|entry| FileEntry {
                    name: entry.name.clone(),
                    binding: entry.binding.clone(),
                    token_sha256: hex(&entry.hash),
                })
                .collect(),
            host_prompt: self
                .host_prompt
                .iter()
                .map(|entry| FileHostEntry {
                    name: entry.name.clone(),
                    token_sha256: hex(&entry.hash),
                })
                .collect(),
        };
        let body = serde_json::to_vec_pretty(&file).map_err(io::Error::other)?;
        let dir = path.parent().filter(|p| !p.as_os_str().is_empty());
        if let Some(dir) = dir {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
        // A stale temp from a crashed run is ours to clear.
        let _ = std::fs::remove_file(&tmp);
        let result = (|| {
            let mut out = crate::platform::create_private_file(&tmp)?;
            out.write_all(&body)?;
            out.sync_all()?;
            drop(out);
            std::fs::rename(&tmp, path)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp);
            return result;
        }
        // Make the rename durable, so a removed caller does not come back
        // after a power cut. The file is already in place, so a failure here is
        // logged and not reported as a failed save.
        if let Err(err) = sync_dir(dir.unwrap_or(Path::new("."))) {
            tracing::warn!(%err, "could not sync the caller registry directory");
        }
        result
    }

    fn position(&self, name: &str) -> Option<usize> {
        self.entries.iter().position(|entry| entry.name == name)
    }

    fn host_position(&self, name: &str) -> Option<usize> {
        self.host_prompt.iter().position(|entry| entry.name == name)
    }

    /// Pane callers and host-prompt callers share one namespace.
    fn name_taken(&self, name: &str) -> bool {
        self.position(name).is_some() || self.host_position(name).is_some()
    }

    /// Register `name` for `target` and return its token. The token is not
    /// kept; only its sha256 is.
    pub(crate) fn add(&mut self, name: &str, target: AccessBindingId) -> io::Result<String> {
        if !valid_caller_name(name) {
            return Err(invalid("caller name must match [a-z0-9][a-z0-9_-]{0,63}"));
        }
        if self.name_taken(name) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("caller {name} already exists"),
            ));
        }
        let token = mint_token()?;
        self.entries.push(Entry {
            name: name.to_string(),
            binding: target,
            hash: hash_token(&token),
        });
        Ok(token)
    }

    /// Register `name` as a host-prompt caller and return its token. The name shares one
    /// namespace with the pane callers. The token is not kept; only its sha256 is.
    pub(crate) fn add_host_prompt(&mut self, name: &str) -> io::Result<String> {
        if !valid_caller_name(name) {
            return Err(invalid("caller name must match [a-z0-9][a-z0-9_-]{0,63}"));
        }
        if self.name_taken(name) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("caller {name} already exists"),
            ));
        }
        let token = mint_token()?;
        self.host_prompt.push(HostEntry {
            name: name.to_string(),
            hash: hash_token(&token),
        });
        Ok(token)
    }

    /// The host-prompt caller a token belongs to. Every host-prompt entry is compared, so
    /// the time taken does not depend on which entry matches or where.
    pub(crate) fn lookup_host_prompt(&self, token: &str) -> Option<String> {
        let presented = hash_token(token);
        let mut found: Option<&HostEntry> = None;
        for entry in &self.host_prompt {
            if ct_eq(&entry.hash, &presented) {
                found = Some(entry);
            }
        }
        found.map(|entry| entry.name.clone())
    }

    /// Whether `name` is a host-prompt caller.
    pub(crate) fn is_host_prompt(&self, name: &str) -> bool {
        self.host_position(name).is_some()
    }

    /// True when at least one host-prompt caller is registered.
    pub(crate) fn has_host_prompt(&self) -> bool {
        !self.host_prompt.is_empty()
    }

    /// Names of the host-prompt callers, in registration order.
    pub(crate) fn host_prompt_callers(&self) -> impl Iterator<Item = &str> {
        self.host_prompt.iter().map(|entry| entry.name.as_str())
    }

    /// Replace `name`'s token; the old one stops working.
    pub(crate) fn rotate(&mut self, name: &str) -> io::Result<String> {
        if let Some(index) = self.host_position(name) {
            let token = mint_token()?;
            self.host_prompt[index].hash = hash_token(&token);
            return Ok(token);
        }
        let index = self.position(name).ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, format!("no caller named {name}"))
        })?;
        let token = mint_token()?;
        self.entries[index].hash = hash_token(&token);
        Ok(token)
    }

    pub(crate) fn retarget(&mut self, name: &str, target: AccessBindingId) -> Result<(), String> {
        if self.is_host_prompt(name) {
            return Err(format!(
                "caller {name} is a host-prompt caller and has no target pane"
            ));
        }
        let index = self
            .position(name)
            .ok_or_else(|| format!("no caller named {name}"))?;
        self.entries[index].binding = target;
        Ok(())
    }

    pub(crate) fn remove(&mut self, name: &str) -> bool {
        if let Some(index) = self.host_position(name) {
            self.host_prompt.remove(index);
            return true;
        }
        match self.position(name) {
            Some(index) => {
                self.entries.remove(index);
                true
            }
            None => false,
        }
    }

    /// The caller a token belongs to. Every entry is compared, so the time
    /// taken does not depend on which entry matches or where.
    pub(crate) fn lookup(&self, token: &str) -> Option<(String, AccessBindingId)> {
        let presented = hash_token(token);
        let mut found: Option<&Entry> = None;
        for entry in &self.entries {
            if ct_eq(&entry.hash, &presented) {
                found = Some(entry);
            }
        }
        found.map(|entry| (entry.name.clone(), entry.binding.clone()))
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.host_prompt.is_empty()
    }

    /// Name and binding of every caller, in registration order.
    pub(crate) fn callers(&self) -> impl Iterator<Item = (&str, &AccessBindingId)> {
        self.entries
            .iter()
            .map(|entry| (entry.name.as_str(), &entry.binding))
    }
}

/// A scratch directory under the system temp dir, removed on drop. Tests
/// point the registry at one so they never touch the real data dir.
#[cfg(test)]
pub(crate) struct TestDir(PathBuf);

#[cfg(test)]
impl TestDir {
    pub(crate) fn new(label: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("herdr-callers-{label}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    /// Write `text` to `path` with mode 0600, whatever the umask: the
    /// registry refuses a file that group or others can write.
    pub(crate) fn write_private(path: &Path, text: &str) {
        std::fs::write(path, text).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
    }
}

#[cfg(test)]
impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bid(n: u8) -> AccessBindingId {
        AccessBindingId::parse(&format!("acc_{n:032x}")).unwrap()
    }

    fn temp_dir() -> TestDir {
        TestDir::new("registry")
    }

    #[test]
    fn a_host_prompt_token_looks_up_to_its_name_and_nothing_else() {
        let mut registry = CallerRegistry::default();
        let pane = registry.add("ops", bid(1)).unwrap();
        let host = registry.add_host_prompt("waker").unwrap();
        assert_eq!(
            registry.lookup_host_prompt(&host),
            Some("waker".to_string())
        );
        assert_eq!(registry.lookup(&host), None);
        assert_eq!(registry.lookup_host_prompt(&pane), None);
        assert_eq!(registry.lookup_host_prompt(&"0".repeat(64)), None);
        assert_eq!(registry.lookup_host_prompt(""), None);
        assert!(!registry.is_empty());
    }

    #[test]
    fn host_prompt_and_pane_callers_share_one_namespace() {
        let mut registry = CallerRegistry::default();
        registry.add("ops", bid(1)).unwrap();
        let e = registry.add_host_prompt("ops").unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        registry.add_host_prompt("waker").unwrap();
        let e = registry.add("waker", bid(2)).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        let e = registry.add_host_prompt("waker").unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
    }

    #[test]
    fn a_host_prompt_name_is_validated() {
        let mut registry = CallerRegistry::default();
        let e = registry.add_host_prompt("Bad Name").unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn rotate_and_remove_reach_a_host_prompt_caller() {
        let mut registry = CallerRegistry::default();
        let old = registry.add_host_prompt("waker").unwrap();
        let new = registry.rotate("waker").unwrap();
        assert_ne!(old, new);
        assert_eq!(registry.lookup_host_prompt(&old), None);
        assert_eq!(registry.lookup_host_prompt(&new), Some("waker".to_string()));
        assert!(registry.remove("waker"));
        assert_eq!(registry.lookup_host_prompt(&new), None);
        assert!(registry.is_empty());
    }

    #[test]
    fn a_host_prompt_caller_cannot_be_retargeted() {
        let mut registry = CallerRegistry::default();
        let token = registry.add_host_prompt("waker").unwrap();
        assert!(registry.retarget("waker", bid(1)).is_err());
        assert_eq!(registry.lookup(&token), None);
        assert_eq!(
            registry.lookup_host_prompt(&token),
            Some("waker".to_string())
        );
    }

    #[test]
    fn host_prompt_callers_survive_save_and_load() {
        let dir = temp_dir();
        let path = dir.path().join("access-callers.json");
        let mut registry = CallerRegistry::default();
        let pane = registry.add("ops", bid(1)).unwrap();
        let host = registry.add_host_prompt("waker").unwrap();
        registry.save(&path).unwrap();
        let loaded = CallerRegistry::load(&path).unwrap();
        assert_eq!(loaded, registry);
        assert_eq!(loaded.lookup(&pane), Some(("ops".to_string(), bid(1))));
        assert_eq!(loaded.lookup_host_prompt(&host), Some("waker".to_string()));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains(&host), "the registry file holds a token");
    }

    #[test]
    fn a_registry_file_from_before_host_prompt_callers_still_loads() {
        let dir = temp_dir();
        let path = dir.path().join("access-callers.json");
        let mut registry = CallerRegistry::default();
        let token = registry.add("ops", bid(1)).unwrap();
        registry.save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("host_prompt"), "{text}");
        let loaded = CallerRegistry::load(&path).unwrap();
        assert_eq!(loaded.lookup(&token), Some(("ops".to_string(), bid(1))));
    }

    #[test]
    fn a_registry_file_with_one_name_in_both_lists_is_refused() {
        let dir = temp_dir();
        let path = dir.path().join("access-callers.json");
        let hash = "0".repeat(64);
        let text = format!(
            "{{\"callers\":[{{\"name\":\"ops\",\"binding\":\"{}\",\"token_sha256\":\"{hash}\"}}],\"host_prompt\":[{{\"name\":\"ops\",\"token_sha256\":\"{hash}\"}}]}}",
            bid(1)
        );
        TestDir::write_private(&path, &text);
        let e = CallerRegistry::load(&path).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn add_returns_token_and_lookup_matches() {
        let mut registry = CallerRegistry::default();
        assert!(registry.is_empty());
        let token = registry.add("alice", bid(1)).unwrap();
        assert!(!registry.is_empty());
        assert_eq!(registry.lookup(&token), Some(("alice".to_string(), bid(1))));
        let other = registry.add("bob", bid(2)).unwrap();
        assert_eq!(registry.lookup(&other), Some(("bob".to_string(), bid(2))));
        assert_eq!(registry.lookup(&token), Some(("alice".to_string(), bid(1))));
    }

    #[test]
    fn lookup_wrong_token_is_none() {
        let mut registry = CallerRegistry::default();
        let token = registry.add("alice", bid(1)).unwrap();
        assert_eq!(registry.lookup(&"0".repeat(64)), None);
        assert_eq!(registry.lookup(""), None);
        assert_eq!(registry.lookup(&token[..63]), None);
        assert_eq!(registry.lookup(&format!("{token}0")), None);
        assert_eq!(CallerRegistry::default().lookup(&token), None);
    }

    #[test]
    fn rotate_invalidates_old_token() {
        let mut registry = CallerRegistry::default();
        let old = registry.add("alice", bid(1)).unwrap();
        let new = registry.rotate("alice").unwrap();
        assert_ne!(old, new);
        assert_eq!(registry.lookup(&old), None);
        assert_eq!(registry.lookup(&new), Some(("alice".to_string(), bid(1))));
        assert!(registry.rotate("nobody").is_err());
    }

    #[test]
    fn token_is_64_hex_and_unique() {
        let mut registry = CallerRegistry::default();
        let mut seen = std::collections::HashSet::new();
        for i in 0..32 {
            let token = registry.add(&format!("c{i}"), bid(1)).unwrap();
            assert_eq!(token.len(), 64);
            assert!(token
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
            assert!(seen.insert(token));
        }
    }

    #[test]
    fn save_load_roundtrip_mode_0600() {
        let dir = temp_dir();
        let path = dir.path().join("access-callers.json");
        let mut registry = CallerRegistry::default();
        let token = registry.add("alice", bid(1)).unwrap();
        registry.save(&path).unwrap();
        let loaded = CallerRegistry::load(&path).unwrap();
        assert_eq!(loaded, registry);
        assert_eq!(loaded.lookup(&token), Some(("alice".to_string(), bid(1))));
        // Only the hash is on disk.
        assert!(!std::fs::read_to_string(&path).unwrap().contains(&token));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // A second save replaces the file and leaves no temp behind.
        registry.save(&path).unwrap();
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 1);
    }

    #[test]
    fn load_missing_is_empty_and_malformed_is_an_error_without_content() {
        let dir = temp_dir();
        let path = dir.path().join("access-callers.json");
        assert!(CallerRegistry::load(&path).unwrap().is_empty());
        TestDir::write_private(&path, "{\"callers\": SECRET-TEXT");
        let err = CallerRegistry::load(&path).unwrap_err();
        assert!(!err.to_string().contains("SECRET-TEXT"));
        std::fs::write(
            &path,
            format!(
                "{{\"callers\":[{{\"name\":\"Bad Name\",\"binding\":\"{}\",\"token_sha256\":\"{}\"}}]}}",
                bid(1),
                "0".repeat(64)
            ),
        )
        .unwrap();
        assert!(CallerRegistry::load(&path).is_err());
    }

    #[test]
    fn names_are_validated_and_unique() {
        let mut registry = CallerRegistry::default();
        for bad in ["", "Alice", "-a", "a b", &"a".repeat(65)] {
            assert!(registry.add(bad, bid(1)).is_err(), "{bad:?}");
        }
        registry.add("alice", bid(1)).unwrap();
        assert!(registry.add("alice", bid(2)).is_err());
        assert!(registry.add(&"a".repeat(64), bid(1)).is_ok());
    }

    #[test]
    fn retarget_and_remove() {
        let mut registry = CallerRegistry::default();
        let token = registry.add("alice", bid(1)).unwrap();
        registry.retarget("alice", bid(2)).unwrap();
        assert_eq!(registry.lookup(&token), Some(("alice".to_string(), bid(2))));
        assert!(registry.retarget("nobody", bid(2)).is_err());
        assert!(registry.remove("alice"));
        assert!(!registry.remove("alice"));
        assert_eq!(registry.lookup(&token), None);
    }

    /// The text of the first `fn <name>(` in this file, to its closing brace
    /// at `indent`.
    fn body_of(name: &str, indent: &str) -> &'static str {
        const SOURCE: &str = include_str!("registry.rs");
        let start = SOURCE.find(&format!("fn {name}(")).unwrap();
        let end = SOURCE[start..].find(&format!("\n{indent}}}\n")).unwrap();
        &SOURCE[start..start + end]
    }

    #[test]
    fn ct_eq_looks_at_every_byte() {
        let base = [7u8; 32];
        assert!(ct_eq(&base, &base));
        for i in 0..32 {
            let mut other = base;
            other[i] ^= 1;
            assert!(!ct_eq(&base, &other), "byte {i}");
        }
        // The shape that keeps the time flat: an accumulator, no early exit.
        let body = body_of("ct_eq", "");
        assert!(body.contains("diff |="), "{body}");
        for banned in [
            "return", "break", "?;", "&&", ".all(", ".any(", ".eq(", " == b",
        ] {
            assert!(!body.contains(banned), "ct_eq must not contain {banned:?}");
        }
    }

    #[test]
    fn lookup_visits_every_entry_without_stopping_at_a_match() {
        let body = body_of("lookup", "    ");
        assert!(body.contains("for entry in &self.entries"), "{body}");
        assert!(body.contains("ct_eq(&entry.hash, &presented)"), "{body}");
        for banned in [
            "return",
            "break",
            "?;",
            ".find(",
            ".position(",
            ".any(",
            ".iter().find",
        ] {
            assert!(!body.contains(banned), "lookup must not contain {banned:?}");
        }
        // And the answer is still right with the match first, middle and last.
        let mut registry = CallerRegistry::default();
        let tokens: Vec<_> = (0..5)
            .map(|i| registry.add(&format!("c{i}"), bid(i as u8)).unwrap())
            .collect();
        for (i, token) in tokens.iter().enumerate() {
            assert_eq!(
                registry.lookup(token),
                Some((format!("c{i}"), bid(i as u8)))
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn load_refuses_a_registry_that_group_or_others_can_write() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir();
        let path = dir.path().join("access-callers.json");
        let mut registry = CallerRegistry::default();
        registry.add("alice", bid(1)).unwrap();
        registry.save(&path).unwrap();
        let set_mode = |mode: u32| {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        for mode in [0o620, 0o660, 0o602, 0o666, 0o777] {
            set_mode(mode);
            let err = CallerRegistry::load(&path).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::PermissionDenied, "{mode:o}");
            let message = err.to_string();
            assert!(message.contains("writable"), "{message}");
            assert!(message.contains(&path.display().to_string()), "{message}");
            assert!(message.contains("chmod 600"), "{message}");
            // The file's content is not in the diagnostic.
            assert!(!message.contains("alice"), "{message}");
        }
        // Owner-only and read-only-by-others are fine.
        for mode in [0o600, 0o640, 0o644, 0o400] {
            set_mode(mode);
            assert_eq!(CallerRegistry::load(&path).unwrap(), registry, "{mode:o}");
        }
    }

    #[test]
    fn load_refuses_a_registry_owned_by_another_user() {
        let dir = temp_dir();
        let path = dir.path().join("access-callers.json");
        let mut registry = CallerRegistry::default();
        registry.add("alice", bid(1)).unwrap();
        registry.save(&path).unwrap();
        let err = CallerRegistry::load_checked(&path, |_| Ok(true)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        let message = err.to_string();
        assert!(message.contains("not owned"), "{message}");
        assert!(message.contains(&path.display().to_string()), "{message}");
        assert!(!message.contains("alice"), "{message}");
        // The same file loads when its owner is the current user.
        assert_eq!(
            CallerRegistry::load_checked(&path, |_| Ok(false)).unwrap(),
            registry
        );
        assert_eq!(CallerRegistry::load(&path).unwrap(), registry);
    }

    #[test]
    fn debug_shows_no_token_or_hash() {
        let mut registry = CallerRegistry::default();
        let token = registry.add("alice", bid(1)).unwrap();
        let text = format!("{registry:?}");
        assert!(!text.contains(&token));
        assert!(!text.contains(&hex(&hash_token(&token))));
    }
}
