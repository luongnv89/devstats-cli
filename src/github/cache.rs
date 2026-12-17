//! On-disk cache for successful GET responses, so repeat runs skip the network
//! (and the 30 requests/minute Search limit).
//!
//! Location: $DEVSTATS_CACHE_DIR, else $XDG_CACHE_HOME/devstats, else ~/.cache/devstats.
//! Entries expire after one hour ($DEVSTATS_CACHE_TTL seconds overrides it).
//! A token can read private repositories, so entries are keyed by a fingerprint of the
//! credential plus the URL: a run never sees what another token (or no token) fetched.
//! The fingerprint is a hash; the token itself is never written. On Unix the directory
//! is created 0700 and the files 0600.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
#[cfg(test)]
use serde_json::json;
use serde_json::Value;

use super::Resp;

pub struct Cache {
    dir: PathBuf,
    ttl: u64,
    /// `anon` without a token, else a hash of the token.
    fingerprint: String,
}

// Preserve the sorted keys of the original JSON object without cloning its body.
#[derive(Deserialize, Serialize)]
struct Entry<'a, B> {
    body: B,
    fp: &'a str,
    last: Option<u64>,
    next: Option<&'a str>,
    status: u16,
    t: u64,
    url: &'a str,
}

impl Cache {
    pub fn from_env(token: Option<&str>) -> Option<Cache> {
        let var = |k: &str| {
            std::env::var_os(k)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let dir = var("DEVSTATS_CACHE_DIR")
            .or_else(|| var("XDG_CACHE_HOME").map(|d| d.join("devstats")))
            .or_else(|| var("HOME").map(|h| h.join(".cache").join("devstats")))?;
        let ttl = std::env::var("DEVSTATS_CACHE_TTL")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(3600);
        Some(Cache {
            dir,
            ttl,
            fingerprint: fingerprint(token),
        })
    }

    pub fn dir(&self) -> &std::path::Path {
        &self.dir
    }

    fn path(&self, url: &str) -> PathBuf {
        let key = fnv1a(&format!("{}\n{url}", self.fingerprint));
        self.dir.join(format!("{key:016x}.json"))
    }

    /// A fresh cached response for `url`, if there is one.
    pub fn get(&self, url: &str) -> Option<Resp> {
        let text = std::fs::read_to_string(self.path(url)).ok()?;
        let mut v: Value = serde_json::from_str(&text).ok()?;
        if v["url"].as_str() != Some(url)
            || v["fp"].as_str() != Some(&self.fingerprint)
            || now().saturating_sub(v["t"].as_u64()?) > self.ttl
        {
            return None;
        }
        Some(Resp {
            status: v["status"].as_u64()? as u16,
            body: v.get_mut("body").map(Value::take).unwrap_or_default(),
            next: v["next"].as_str().map(str::to_string),
            last: v["last"].as_u64(),
        })
    }

    // Only use the specialized decoder for exactly the JSON our writer emits.
    // Other shapes (including positional arrays accepted by Serde structs)
    // must go through the permissive Value parser instead.
    pub(super) fn canonical_body<B>(&self, url: &str) -> Option<B>
    where
        B: serde::de::DeserializeOwned + Serialize,
    {
        let text = std::fs::read_to_string(self.path(url)).ok()?;
        let entry: Entry<'_, B> = serde_json::from_str(&text).ok()?;
        if entry.url != url
            || entry.fp != self.fingerprint
            || entry.status != 200
            || now().saturating_sub(entry.t) > self.ttl
            || serde_json::to_string(&entry).ok()? != text
        {
            return None;
        }
        Some(entry.body)
    }

    /// Store a response; failures are ignored (the cache is only an optimization).
    pub fn put(&self, url: &str, r: &Resp) {
        if create_private_dir(&self.dir).is_err() {
            return;
        }
        let entry = Entry {
            body: &r.body,
            fp: &self.fingerprint,
            last: r.last,
            next: r.next.as_deref(),
            status: r.status,
            t: now(),
            url,
        };
        let Ok(bytes) = serde_json::to_vec(&entry) else {
            return;
        };
        let path = self.path(url);
        let tmp = path.with_extension(format!("tmp{}", std::process::id()));
        if write_private(&tmp, &bytes).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

/// `anon`, or a hash of the token (never the token itself).
fn fingerprint(token: Option<&str>) -> String {
    match token {
        None => "anon".into(),
        Some(t) => format!("{:016x}", fnv1a(&format!("devstats-cache-token\n{t}"))),
    }
}

fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    b.create(dir)
}

fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path)?.write_all(data)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn fnv1a(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100000001b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_expiry() {
        let dir = tempfile::tempdir().unwrap();
        let c = Cache {
            dir: dir.path().to_path_buf(),
            ttl: 3600,
            fingerprint: fingerprint(None),
        };
        let r = Resp {
            status: 200,
            body: json!([1, 2]),
            next: Some("https://x/2".into()),
            last: Some(7),
        };
        assert!(c.get("https://x/1").is_none());
        c.put("https://x/1", &r);
        let got = c.get("https://x/1").unwrap();
        assert_eq!(
            (got.status, got.body, got.next, got.last),
            (200, json!([1, 2]), Some("https://x/2".into()), Some(7))
        );
        let expired = Cache {
            dir: dir.path().to_path_buf(),
            ttl: 0,
            fingerprint: fingerprint(None),
        };
        std::thread::sleep(std::time::Duration::from_millis(1100));
        assert!(expired.get("https://x/1").is_none());
    }
    #[test]
    fn entries_are_separated_per_token() {
        let dir = tempfile::tempdir().unwrap();
        let cache = |token: Option<&str>| Cache {
            dir: dir.path().to_path_buf(),
            ttl: 3600,
            fingerprint: fingerprint(token),
        };
        let (anon, a, b) = (cache(None), cache(Some("tok-a")), cache(Some("tok-b")));
        let url = "https://x/orgs/acme/repos";
        let paths = [anon.path(url), a.path(url), b.path(url)];
        assert!(paths[0] != paths[1] && paths[1] != paths[2] && paths[0] != paths[2]);
        let r = Resp {
            status: 200,
            body: json!(["private"]),
            next: None,
            last: None,
        };
        a.put(url, &r);
        assert!(anon.get(url).is_none());
        assert!(b.get(url).is_none());
        assert_eq!(
            cache(Some("tok-a")).get(url).unwrap().body,
            json!(["private"])
        );
        // An entry copied under another key is still rejected by its fingerprint.
        std::fs::copy(a.path(url), b.path(url)).unwrap();
        assert!(b.get(url).is_none());
        let text = std::fs::read_to_string(a.path(url)).unwrap();
        assert!(!text.contains("tok-a"), "the token is never written");
    }

    #[cfg(unix)]
    #[test]
    fn cache_dir_and_files_are_private_on_unix() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let c = Cache {
            dir: root.path().join("devstats"),
            ttl: 3600,
            fingerprint: fingerprint(Some("t")),
        };
        let r = Resp {
            status: 200,
            body: json!([]),
            next: None,
            last: None,
        };
        c.put("https://x/1", &r);
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(c.dir()), 0o700);
        assert_eq!(mode(&c.path("https://x/1")), 0o600);
    }

    /// A cache holding one writer-canonical 200 entry, plus its url.
    fn canonical_fixture() -> (tempfile::TempDir, Cache, String) {
        let dir = tempfile::tempdir().unwrap();
        let c = Cache {
            dir: dir.path().to_path_buf(),
            ttl: 3600,
            fingerprint: fingerprint(None),
        };
        let url = "https://x/1".to_string();
        let r = Resp {
            status: 200,
            body: json!([1, 2]),
            next: None,
            last: None,
        };
        c.put(&url, &r);
        (dir, c, url)
    }

    /// Hand-edit the cache file for `url` (parse, mutate, re-serialize).
    fn rewrite_entry(c: &Cache, url: &str, f: impl FnOnce(&mut Value)) {
        let path = c.path(url);
        let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        f(&mut v);
        std::fs::write(&path, serde_json::to_string(&v).unwrap()).unwrap();
    }

    #[test]
    fn canonical_body_accepts_writer_canonical_entry() {
        let (_dir, c, url) = canonical_fixture();
        let body: Vec<u64> = c.canonical_body(&url).unwrap();
        assert_eq!(body, vec![1, 2]);
    }

    #[test]
    fn canonical_body_rejects_url_mismatch() {
        let (_dir, c, url) = canonical_fixture();
        rewrite_entry(&c, &url, |v| v["url"] = json!("https://x/other"));
        assert!(c.canonical_body::<Value>(&url).is_none());
        assert!(c.get(&url).is_none(), "get() checks the url as well");
    }

    #[test]
    fn canonical_body_rejects_wrong_fingerprint() {
        let (_dir, c, url) = canonical_fixture();
        rewrite_entry(&c, &url, |v| {
            v["fp"] = json!(fingerprint(Some("other-token")))
        });
        assert!(c.canonical_body::<Value>(&url).is_none());
        assert!(
            c.get(&url).is_none(),
            "get() checks the fingerprint as well"
        );
    }

    #[test]
    fn canonical_body_rejects_non_200_status() {
        let (_dir, c, url) = canonical_fixture();
        rewrite_entry(&c, &url, |v| v["status"] = json!(500));
        assert!(c.canonical_body::<Value>(&url).is_none());
        let got = c.get(&url).expect("get() serves any status");
        assert_eq!((got.status, got.body), (500, json!([1, 2])));
    }

    #[test]
    fn canonical_body_rejects_expired_entry() {
        let (_dir, c, url) = canonical_fixture();
        rewrite_entry(&c, &url, |v| v["t"] = json!(0));
        assert!(c.canonical_body::<Value>(&url).is_none());
        assert!(c.get(&url).is_none(), "expired for get() as well");
    }

    #[test]
    fn canonical_body_rejects_non_canonical_json() {
        let (_dir, c, url) = canonical_fixture();
        // An unknown top-level field is dropped by the typed Entry, so the
        // exact round-trip fails while the permissive Value parser still serves it.
        rewrite_entry(&c, &url, |v| v["extra"] = json!("unknown field"));
        assert!(c.canonical_body::<Value>(&url).is_none());
        assert_eq!(c.get(&url).unwrap().body, json!([1, 2]));
        // Pretty-printed JSON parses fine but is not the writer's compact form.
        let (_dir, c, url) = canonical_fixture();
        let path = c.path(&url);
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        std::fs::write(&path, serde_json::to_string_pretty(&v).unwrap()).unwrap();
        assert!(c.canonical_body::<Value>(&url).is_none());
        assert_eq!(c.get(&url).unwrap().body, json!([1, 2]));
    }
}
