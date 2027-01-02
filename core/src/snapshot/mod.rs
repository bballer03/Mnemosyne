//! Snapshot persistence: serialize an already-parsed `(ObjectGraph,
//! DominatorTree)` pair to disk so a later invocation can skip the HPROF
//! binary parse entirely (parse-once-query-many, M9).
//!
//! Structural template: [`crate::mcp::session::McpSessionStore`]. This
//! module mirrors its shape exactly rather than reinventing it:
//! - Atomic write: serialize to `<key>.tmp`, then a rename-based swap into
//!   `<key>.json` via [`crate::mcp::session::replace_session_file`] (backs
//!   up any existing target and restores it if the final rename fails --
//!   required for correctness on Windows, where a plain `fs::rename` fails
//!   outright when the destination already exists).
//! - `schema_version: u32` versioning convention, mirroring
//!   `PersistedAiSession::session_version`.
//!
//! Slice 9.A shipped [`SnapshotStore::new`], [`SnapshotStore::ensure_root`],
//! [`SnapshotStore::save`], [`SnapshotStore::load`]. Slice 9.B added
//! [`SnapshotStore::list`], [`SnapshotStore::remove`], and
//! [`SnapshotStore::find_fresh_for_heap`] (cache-key resolution by heap path
//! plus staleness detection). Slice 9.C (this pass) adds
//! [`SnapshotStore::load_checked`] -- the loud counterpart to
//! `find_fresh_for_heap` used by CLI `--snapshot <key>` call sites -- and
//! wires everything into the CLI (`cli/src/main.rs`). MCP wiring remains
//! Slice 9.D. See `docs/archive/design/milestone-9-snapshot-persistence.md`.
//!
//! ## Design note: where staleness checking lives (Slice 9.B decision)
//!
//! [`SnapshotStore::load`] (Slice 9.A) deliberately does **not** gain a
//! staleness check in this slice, even though the concept (schema-version /
//! source-hash mismatch) now exists via [`SnapshotStore::find_fresh_for_heap`].
//! This is intentional, not an oversight:
//!
//! - Per the design doc §7, the *auto-discovery* path (no explicit
//!   `--snapshot <key>` from the user) must treat every kind of miss --
//!   "never cached", "schema mismatch", "source hash changed" -- identically
//!   and silently: fall through to a normal parse. That is exactly what
//!   [`SnapshotStore::find_fresh_for_heap`] implements: `Ok(None)` for all
//!   three, never an error.
//! - The *explicit* path (`--snapshot <key>` / `snapshot load <key>`) is
//!   supposed to be loud instead: a stale or mismatched explicit key should
//!   surface `snapshot_schema_mismatch` / `snapshot_stale_source` as
//!   distinct structured errors (§6.1, §7's exit-code table 11/12), not the
//!   generic `snapshot_corrupt`/`snapshot_not_found` `load` returns today.
//!   That behavior is user-facing CLI/MCP plumbing -- it needs the resolved
//!   `heap_path` the *user* asked to validate against, which only exists at
//!   the Slice 9.C/9.D call sites (`load(key)` alone has no heap path to
//!   re-hash against; the key might not even be a hash, per its own
//!   `key: sha256 hash OR direct file path` contract). Teaching `load`
//!   itself to loudly detect schema mismatches (it already *can* -- the
//!   deserialized manifest's `schema_version` is right there) is cheap and
//!   arguably belongs here, but doing the *source-hash* half of loud
//!   staleness detection inside `load` would require also threading a heap
//!   path into a method whose whole point is "load by key, no heap path
//!   needed." Splitting loud-schema-in-`load` from loud-source-hash-in-9.C
//!   would leave the two staleness triggers inconsistent about which layer
//!   owns them. **Decision: keep `load` exactly as Slice 9.A shipped it
//!   (key -> payload or `snapshot_not_found`/`snapshot_corrupt`), and defer
//!   both loud staleness errors (`snapshot_schema_mismatch`,
//!   `snapshot_stale_source`) to Slice 9.C**, where the CLI/MCP call site
//!   has both the resolved key *and* the user-provided heap path available
//!   to build the complete, consistent error. Slice 9.B only implements the
//!   silent auto-discovery half of staleness (`find_fresh_for_heap`).
//!
//!   **Resolution (Slice 9.C):** the loud-staleness logic landed as a new
//!   [`SnapshotStore::load_checked`] method on this same store, not inlined
//!   separately at each CLI call site. Both loud checks (schema version,
//!   source hash) need the same two inputs (`key`, `heap_path`) and the
//!   same `sha256_of_file` helper this module already owns privately, so a
//!   shared method avoids duplicating hashing/error-construction logic
//!   across five CLI command handlers (`analyze`, `leaks`, `gc-path`,
//!   `inspect`, `query`) plus `snapshot load`. `load` itself remains
//!   untouched, preserving Slice 9.A's contract for every existing caller.

mod api;
pub(crate) mod column;
mod index;
pub use api::{Object, ObjectIds, Snapshot};

use crate::hprof::heaps::{self, selected_heap};
use crate::operation::{self, NoopOperationObserver, OperationPhase};
use std::{
    fmt::Write as _,
    fs::{self, File},
    io::Read,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::hprof::values::{self, Values};
use crate::{
    errors::{CoreError, CoreResult},
    graph::DominatorTree,
    hprof::ObjectGraph,
    mcp::session::{replace_session_file, timestamp_now},
};
use std::path::Path;

/// Snapshot payload schema version. Bump this whenever the serialized shape
/// of `ObjectGraph`/`DominatorTree` (or `SnapshotPayload` itself) changes in
/// a wire-incompatible way. `mnemosyne_version` is informational only --
/// `schema_version` is the enforced compatibility contract.
pub const SNAPSHOT_SCHEMA_VERSION: u32 = 11;

/// Hash of the parser, graph and snapshot source this binary was built from
/// (see `build.rs`). A snapshot written by other code may hold wrong numbers,
/// so it counts as a schema mismatch.
const ENGINE_FINGERPRINT: &str = env!("ENGINE_FINGERPRINT");

/// Small header describing a saved snapshot. Serialized alongside the full
/// payload today (Slice 9.A); a future slice may also persist it standalone
/// for cheap `snapshot list` reads without deserializing the full graph.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotManifest {
    pub schema_version: u32,
    pub heap_sha256: String,
    /// Recorded for display purposes only (e.g. a future `snapshot list`).
    /// Never trusted for cache-identity -- `heap_sha256` is.
    pub heap_path: String,
    /// Creation timestamp. Uses the same epoch-seconds-as-string convention
    /// as `PersistedAiSession::created_at` (via
    /// [`crate::mcp::session::timestamp_now`]): this workspace has no
    /// RFC3339-formatting crate as a dependency, and Slice 9.A does not add
    /// one, so the existing timestamp approach is reused verbatim rather
    /// than introducing a second, inconsistent convention.
    pub created_at: String,
    pub mnemosyne_version: String,
    pub object_count: usize,
    /// Which parser and graph code wrote this snapshot. Empty in snapshots
    /// written before it was recorded.
    #[serde(default)]
    pub engine_fingerprint: String,
}

impl SnapshotManifest {
    fn check_compatible(&self) -> CoreResult<()> {
        if self.schema_version != SNAPSHOT_SCHEMA_VERSION {
            return Err(snapshot_error(
                "snapshot_schema_mismatch",
                format!(
                    "cached snapshot schema_version={}, running binary expects schema_version={SNAPSHOT_SCHEMA_VERSION}",
                    self.schema_version
                ),
            ));
        }
        if self.engine_fingerprint != ENGINE_FINGERPRINT {
            return Err(snapshot_error(
                "snapshot_schema_mismatch",
                "cached snapshot was written by a build with different parser or graph code",
            ));
        }
        Ok(())
    }
}

/// A dump as the index holds it.
#[derive(Debug, Clone)]
pub struct SnapshotPayload {
    pub manifest: SnapshotManifest,
    pub object_graph: ObjectGraph,
    pub dominator_tree: DominatorTree,
}

/// On-disk store for snapshot payloads, keyed by heap-file SHA-256 hash.
#[derive(Debug, Clone)]
pub struct SnapshotStore {
    root: PathBuf,
}

impl SnapshotStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn ensure_root(&self) -> CoreResult<()> {
        fs::create_dir_all(&self.root)?;
        Ok(())
    }

    /// Hash `heap_path`'s bytes, build a [`SnapshotPayload`] from `graph`
    /// and `dominator`, and atomically write it to `<sha256>.mnidx` under
    /// this store's root. Returns the manifest that was written -- notably
    /// including `heap_sha256`, the key `load` expects.
    pub fn save(
        &self,
        heap_path: &str,
        graph: &ObjectGraph,
        dominator: &DominatorTree,
    ) -> CoreResult<SnapshotManifest> {
        self.ensure_root()?;
        self.remove_dead_writes();

        // The dump is hashed while the index is written, which holds this in
        // place of the hash until then.
        let unknown = "0".repeat(64);
        let mut manifest = SnapshotManifest {
            schema_version: SNAPSHOT_SCHEMA_VERSION,
            heap_sha256: unknown.clone(),
            heap_path: heap_path.to_string(),
            created_at: timestamp_now(),
            mnemosyne_version: env!("CARGO_PKG_VERSION").to_string(),
            object_count: dominator.node_count(),
            engine_fingerprint: ENGINE_FINGERPRINT.to_string(),
        };

        // A name of its own, so that two writers cannot share one file.
        static WRITES: AtomicU64 = AtomicU64::new(0);
        let temp = self.root.join(format!(
            "{unknown}.{}-{}.tmp",
            std::process::id(),
            WRITES.fetch_add(1, Ordering::Relaxed)
        ));
        let started = Instant::now();
        let step = |done| {
            operation::report_step(
                &NoopOperationObserver,
                OperationPhase::Committing,
                started,
                done,
                1,
            )
        };
        step(0);
        let file = File::create(&temp)?;
        // Held until the file has its final name: see `remove_dead_writes`. A
        // file system without locks refuses the other side too.
        let _ = file.lock();
        let written = std::thread::scope(|scope| {
            let hash = scope.spawn(|| sha256_of_file(heap_path));
            let at = index::write(&file, &manifest, graph, dominator)?;
            let hash = hash.join().expect("hashing does not panic")?;
            index::set_hash(&file, at, &hash)?;
            Ok::<_, CoreError>(hash)
        });
        let heap_sha256 = match written {
            Ok(hash) => hash,
            Err(err) => {
                let _ = fs::remove_file(&temp);
                return Err(err);
            }
        };
        manifest.heap_sha256 = heap_sha256.clone();
        replace_session_file(
            &temp,
            &self.path_for(&index_key(&heap_sha256, graph.heaps.number())),
        )?;
        drop(file);
        step(1);
        // The cache of builds before the index, no longer read.
        let _ = fs::remove_file(self.root.join(format!("{heap_sha256}.json")));

        Ok(manifest)
    }

    /// Load a previously saved snapshot by its SHA-256 key.
    ///
    /// Returns a structured `snapshot_not_found`/`snapshot_schema_mismatch`/
    /// `snapshot_corrupt` error (never a panic) when the key doesn't exist,
    /// another build wrote it, or the file can't be deserialized -- e.g.
    /// truncated by a crash mid-write, or edited by hand into invalid JSON.
    pub fn load(&self, key: &str) -> CoreResult<SnapshotPayload> {
        let path = self.path_for(key);
        let error = |err| match err {
            index::ReadError::Io(err) => map_load_error(key, err),
            index::ReadError::Corrupt(reason) => snapshot_corrupt(key, &reason),
        };
        // The manifest first: another build's index may not read at all, and
        // is then not corrupt.
        let manifest = index::read_manifest(&path).map_err(error)?;
        manifest.check_compatible()?;
        index::read(&path, manifest).map_err(error)
    }

    /// Load a previously saved snapshot by `key`, then loudly validate it
    /// against `heap_path` (Slice 9.C).
    ///
    /// This is the resolution of the open question left by Slice 9.B's
    /// module-level doc comment above: `load` alone (key -> payload) has no
    /// heap path to re-hash against, so it can only ever surface
    /// `snapshot_not_found`/`snapshot_corrupt`. An *explicit*
    /// `--snapshot <key>` CLI/MCP call site, however, always has both the
    /// resolved key and the user-provided heap path, so this method lives
    /// on `SnapshotStore` (not inlined at each call site) to keep the
    /// staleness rules in one place and reusable across every command that
    /// wires `--snapshot` (`analyze`, `leaks`, `gc-path`, `inspect`,
    /// `query`) plus `snapshot load`.
    ///
    /// Checks, in order:
    /// 1. [`SnapshotStore::load`]'s schema and engine-code check --
    ///    mismatch surfaces `snapshot_schema_mismatch`.
    /// 2. `heap_path`'s *current* on-disk SHA-256 against
    ///    `manifest.heap_sha256` -- mismatch surfaces `snapshot_stale_source`
    ///    (the heap file changed since the snapshot was taken).
    ///
    /// Unlike [`SnapshotStore::find_fresh_for_heap`] (silent, `Ok(None)` on
    /// any staleness), both checks here are loud, structured errors --
    /// exactly the distinction the design doc's exit-code table (§7, codes
    /// 11/12) requires for explicit `--snapshot` usage.
    pub fn load_checked(&self, key: &str, heap_path: &str) -> CoreResult<SnapshotPayload> {
        // A key names the dump; the index of the chosen heap may be beside it.
        let chosen = index_key(key, selected_heap()?);
        let held = if self.path_for(&chosen).exists() {
            chosen.as_str()
        } else {
            key
        };
        let mut payload = self.load(held)?;

        let stamp = values::stamp(Path::new(heap_path));
        let current_sha256 = sha256_of_file(heap_path)?;
        if payload.manifest.heap_sha256 != current_sha256 {
            return Err(snapshot_error(
                "snapshot_stale_source",
                format!(
                    "heap file '{heap_path}' sha256 no longer matches the cached snapshot for key '{key}'"
                ),
            ));
        }
        let heap = payload.object_graph.heaps.number();
        if heap != selected_heap()? {
            return Err(snapshot_error(
                "snapshot_stale_source",
                format!("snapshot '{key}' holds heap #{heap} of the file, not the one chosen"),
            ));
        }
        heaps::remember(&payload.object_graph.heaps);
        read_from(&mut payload, heap_path, stamp);

        Ok(payload)
    }

    /// List the manifests of every snapshot currently in this store.
    ///
    /// Scans the store root for `*.mnidx` files and reads only the header of
    /// each, not its arrays. A file that fails to parse, or whose manifest
    /// doesn't match [`SnapshotManifest`]'s shape, is skipped (with a `tracing::warn`) rather than failing the whole
    /// listing -- one corrupt entry must not hide every other valid one from
    /// `snapshot list`.
    pub fn list(&self) -> CoreResult<Vec<SnapshotManifest>> {
        self.ensure_root()?;

        let mut manifests = Vec::new();
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("mnidx") {
                continue;
            }

            match index::read_manifest(&path) {
                Ok(manifest) => manifests.push(manifest),
                Err(err) => {
                    tracing::warn!(
                        path = %path.display(),
                        error = ?err,
                        "skipping unreadable snapshot entry during list()"
                    );
                }
            }
        }

        Ok(manifests)
    }

    /// Delete the snapshot stored under `key`.
    ///
    /// Returns `snapshot_not_found` (not a silent success) if no snapshot
    /// exists for `key` -- a `remove` of a nonexistent key is a user error
    /// worth surfacing, not a no-op to swallow.
    pub fn remove(&self, key: &str) -> CoreResult<()> {
        let path = self.path_for(key);
        fs::remove_file(&path).map_err(|err| map_load_error(key, err))?;
        Ok(())
    }

    /// Auto-discovery lookup: hash `heap_path`'s current on-disk bytes and
    /// return the cached snapshot for that hash, if one exists and is
    /// current.
    ///
    /// Returns `Ok(None)` -- never an error -- for every flavor of "no usable
    /// cache entry": nothing has ever been saved for this heap, the cached
    /// entry's `schema_version` or engine code does not match this build,
    /// its recorded `heap_sha256` doesn't match the hash we just computed
    /// (re-derived explicitly here rather than assumed, guarding against a
    /// hand-edited manifest whose `heap_sha256` field was changed without
    /// renaming the file), or the cached entry is corrupt. Per §7 of the
    /// design doc, auto-discovery misses -- including staleness -- are the
    /// expected first-run/cold-cache state, not a failure; only an
    /// *explicit* `--snapshot <key>` / `snapshot load <key>` (Slice 9.C) is
    /// supposed to surface loud `snapshot_schema_mismatch` /
    /// `snapshot_stale_source` errors. A genuine I/O error reading
    /// `heap_path` itself (e.g. it doesn't exist) still propagates as an
    /// error -- that's a problem with the caller's input, not a cache-miss.
    pub fn find_fresh_for_heap(&self, heap_path: &str) -> CoreResult<Option<SnapshotPayload>> {
        // Before hashing, so that a later change to the file is seen.
        let stamp = values::stamp(Path::new(heap_path));
        let current_sha256 = sha256_of_file(heap_path)?;

        let key = index_key(&current_sha256, selected_heap()?);
        let mut payload = match self.load(&key) {
            Ok(payload) => payload,
            // Absent, unreadable or from other code: a miss, not an error.
            Err(_) => return Ok(None),
        };

        if payload.manifest.heap_sha256 != current_sha256 {
            return Ok(None);
        }

        heaps::remember(&payload.object_graph.heaps);
        read_from(&mut payload, heap_path, stamp);
        Ok(Some(payload))
    }

    /// Delete the temporary files of index writes that never finished. A writer
    /// holds a lock on its file, and the lock goes with the process, so a file
    /// that can be locked has no writer.
    fn remove_dead_writes(&self) {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return;
        };
        for path in entries.flatten().map(|entry| entry.path()) {
            if !is_index_temp(&path) {
                continue;
            }
            let Ok(file) = File::open(&path) else {
                continue;
            };
            // An empty file may be a new writer's, not yet locked.
            if file.metadata().is_ok_and(|data| data.len() > 0) && file.try_lock().is_ok() {
                let _ = fs::remove_file(&path);
            }
        }
    }

    fn path_for(&self, key: &str) -> PathBuf {
        self.root.join(format!("{key}.mnidx"))
    }
}

/// Crate-shared lock serializing `MNEMOSYNE_SNAPSHOT_DIR` mutation across
/// every test in this crate's unified `mnemosyne_core` lib test binary --
/// `core::mcp::server` and `core::workflow::compare_snapshots` each used to
/// carry their own *private, per-file* lock for this same env var, which
/// only serialized each file's tests against themselves, not against each
/// other (they still share one process/env space in the same test binary).
/// That gap produced a real, intermittently-reproducing race
/// (`default_snapshot_store_root_honors_env_override`). Mirrors
/// `crate::analysis::mode::test_mode_env_lock`'s existing crate-shared
/// pattern for the same class of problem with `AnalysisMode` env vars.
#[cfg(test)]
pub(crate) fn test_snapshot_env_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

/// The index is found by content, so it may come from another copy of the
/// dump. Names and values are read from the file just hashed.
fn read_from(payload: &mut SnapshotPayload, heap_path: &str, stamp: Option<values::Stamp>) {
    let heap = payload.object_graph.heaps.number();
    payload.object_graph.objects.values = Values::file(Path::new(heap_path), stamp, heap);
    payload.manifest.heap_path = heap_path.to_string();
}

/// Whether a file of the cache is an index being written: `<sha256>.….tmp`.
fn is_index_temp(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "tmp")
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.split_once('.'))
            .is_some_and(|(key, _)| key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The key of the index of one heap of a dump. Heap 1, all there is in most
/// files, is under the dump's hash alone.
fn index_key(sha256: &str, heap: u32) -> String {
    match heap {
        1 => sha256.to_string(),
        heap => format!("{sha256}.heap{heap}"),
    }
}

/// Hex SHA-256 of a file, read in pieces: a dump is too large to hold.
fn sha256_of_file(path: &str) -> CoreResult<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 1 << 16];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => hasher.update(&buffer[..read]),
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(err) => return Err(CoreError::Io(err)),
        }
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(&mut hex, "{byte:02x}");
    }
    Ok(hex)
}

fn map_load_error(key: &str, err: std::io::Error) -> CoreError {
    if err.kind() == std::io::ErrorKind::NotFound {
        return snapshot_error(
            "snapshot_not_found",
            format!("no snapshot found for key '{key}'"),
        );
    }
    CoreError::Io(err)
}

fn snapshot_corrupt(key: &str, reason: &str) -> CoreError {
    snapshot_error(
        "snapshot_corrupt",
        format!("failed to read snapshot '{key}': {reason}"),
    )
}

/// Structured, greppable error identifier, following the same
/// `CoreError::Unsupported("<code>: <detail>")` convention used by M8/M10
/// (see `core::diff::diff_feature_unavailable`).
fn snapshot_error(code: &str, message: impl Into<String>) -> CoreError {
    CoreError::Unsupported(format!("{code}: {}", message.into()))
}

/// Change bytes of an index in place, for tests of unusable ones. `from` and
/// `to` are the same length, so that every offset stays right.
#[cfg(test)]
pub(crate) fn edit_index(path: &std::path::Path, from: &str, to: &str) {
    assert_eq!(from.len(), to.len());
    let mut bytes = fs::read(path).unwrap();
    let at = bytes
        .windows(from.len())
        .position(|window| window == from.as_bytes())
        .expect("the text is in the index");
    bytes[at..at + to.len()].copy_from_slice(to.as_bytes());
    fs::write(path, bytes).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::build_dominator_tree;
    use crate::hprof::{GcRoot, GcRootType, HeapObject, ObjectKind};
    use std::io::Write;
    use tempfile::NamedTempFile;

    fn make_graph() -> ObjectGraph {
        let mut graph = ObjectGraph::new(8);
        graph.objects.insert(
            1,
            HeapObject {
                id: 1,
                class_id: 0x100,
                shallow_size: 10,
                references: vec![2],
                field_data: Vec::new(),
                kind: ObjectKind::Instance,
            },
        );
        graph.objects.insert(
            2,
            HeapObject {
                id: 2,
                class_id: 0x100,
                shallow_size: 20,
                references: Vec::new(),
                field_data: Vec::new(),
                kind: ObjectKind::Instance,
            },
        );
        graph.gc_roots.push(GcRoot {
            object_id: 1,
            root_type: GcRootType::StickyClass,
        });
        graph
    }

    fn write_temp_heap(bytes: &[u8]) -> NamedTempFile {
        let mut file = NamedTempFile::new().unwrap();
        file.write_all(bytes).unwrap();
        file.flush().unwrap();
        file
    }

    #[test]
    fn save_removes_the_temporary_files_of_dead_writers_only() {
        let heap_file = write_temp_heap(b"a dump");
        let root = tempfile::tempdir().unwrap();
        let name = |end: &str| root.path().join(format!("{}{end}", "a".repeat(64)));
        let (dead, alive, empty) = (name(".1-0.tmp"), name(".2-0.tmp"), name(".3-0.tmp"));
        let other = root.path().join("other.tmp");
        for path in [&dead, &alive, &other] {
            fs::write(path, b"part of an index").unwrap();
        }
        fs::write(&empty, b"").unwrap();
        let writer = File::open(&alive).unwrap();
        writer.lock().unwrap();

        let graph = make_graph();
        let dominator = build_dominator_tree(&graph);
        SnapshotStore::new(root.path().to_path_buf())
            .save(heap_file.path().to_str().unwrap(), &graph, &dominator)
            .unwrap();

        assert!(!dead.exists());
        assert!(alive.exists() && empty.exists() && other.exists());
    }

    #[test]
    fn save_then_load_round_trips_manifest_fields() {
        let store_dir = tempfile::tempdir().unwrap();
        let store = SnapshotStore::new(store_dir.path().to_path_buf());
        let heap_file = write_temp_heap(b"pretend hprof bytes");
        let graph = make_graph();
        let dominator = build_dominator_tree(&graph);

        let manifest = store
            .save(heap_file.path().to_str().unwrap(), &graph, &dominator)
            .unwrap();

        assert_eq!(manifest.schema_version, SNAPSHOT_SCHEMA_VERSION);
        assert_eq!(manifest.object_count, 2);

        let loaded = store.load(&manifest.heap_sha256).unwrap();
        assert_eq!(loaded.manifest.heap_sha256, manifest.heap_sha256);
        assert_eq!(loaded.object_graph.objects.len(), 2);
    }

    /// JSON has no NaN or infinity, and `java.lang.Float` and `Double` hold them
    /// as static fields.
    #[test]
    fn static_numbers_that_are_not_finite_are_read_back() {
        use crate::hprof::FieldValue;

        let store_dir = tempfile::tempdir().unwrap();
        let store = SnapshotStore::new(store_dir.path().to_path_buf());
        let heap_file = write_temp_heap(b"pretend hprof bytes");
        let mut graph = make_graph();
        let values = [
            FieldValue::Float(f32::NAN),
            FieldValue::Float(f32::NEG_INFINITY),
            FieldValue::Double(f64::NAN),
            FieldValue::Double(f64::INFINITY),
        ];
        let statics = values.map(|value| ("F".to_string(), value)).to_vec();
        graph.statics.insert(1, statics.clone());
        let dominator = build_dominator_tree(&graph);

        let manifest = store
            .save(heap_file.path().to_str().unwrap(), &graph, &dominator)
            .unwrap();
        let loaded = store.load(&manifest.heap_sha256).unwrap();

        // NaN is not equal to itself, so compare what is written.
        assert_eq!(
            format!("{:?}", loaded.object_graph.statics(1)),
            format!("{statics:?}")
        );
    }

    #[test]
    fn load_missing_key_returns_snapshot_not_found() {
        let store_dir = tempfile::tempdir().unwrap();
        let store = SnapshotStore::new(store_dir.path().to_path_buf());

        let err = store.load("does-not-exist").unwrap_err();

        assert!(err.to_string().contains("snapshot_not_found"));
    }

    #[test]
    fn load_corrupt_file_returns_structured_error_not_panic() {
        let store_dir = tempfile::tempdir().unwrap();
        let store = SnapshotStore::new(store_dir.path().to_path_buf());
        store.ensure_root().unwrap();
        fs::write(store_dir.path().join("deadbeef.mnidx"), b"not an index").unwrap();

        let err = store.load("deadbeef").unwrap_err();

        assert!(err.to_string().contains("snapshot_corrupt"));
    }

    #[test]
    fn cache_of_a_removed_copy_reads_the_dump_that_is_open() {
        let store_dir = tempfile::tempdir().unwrap();
        let store = SnapshotStore::new(store_dir.path().to_path_buf());
        let copy = write_temp_heap(b"pretend hprof bytes");
        let other = write_temp_heap(b"pretend hprof bytes");
        let graph = make_graph();
        let dominator = build_dominator_tree(&graph);
        let manifest = store
            .save(copy.path().to_str().unwrap(), &graph, &dominator)
            .unwrap();
        drop(copy);
        let other = other.path().to_str().unwrap();

        let found = store.find_fresh_for_heap(other).unwrap().unwrap();
        let checked = store.load_checked(&manifest.heap_sha256, other).unwrap();

        assert_eq!(found.manifest.heap_path, other);
        assert_eq!(checked.manifest.heap_path, other);
    }

    #[test]
    fn load_checked_returns_payload_when_fresh() {
        let store_dir = tempfile::tempdir().unwrap();
        let store = SnapshotStore::new(store_dir.path().to_path_buf());
        let heap_file = write_temp_heap(b"pretend hprof bytes");
        let graph = make_graph();
        let dominator = build_dominator_tree(&graph);

        let manifest = store
            .save(heap_file.path().to_str().unwrap(), &graph, &dominator)
            .unwrap();

        let checked = store
            .load_checked(&manifest.heap_sha256, heap_file.path().to_str().unwrap())
            .unwrap();
        assert_eq!(checked.manifest.heap_sha256, manifest.heap_sha256);
    }

    #[test]
    fn load_checked_detects_schema_mismatch() {
        let store_dir = tempfile::tempdir().unwrap();
        let store = SnapshotStore::new(store_dir.path().to_path_buf());
        let heap_file = write_temp_heap(b"pretend hprof bytes");
        let graph = make_graph();
        let dominator = build_dominator_tree(&graph);

        let manifest = store
            .save(heap_file.path().to_str().unwrap(), &graph, &dominator)
            .unwrap();

        // A snapshot saved by an older or newer binary.
        edit_index(
            &store_dir
                .path()
                .join(format!("{}.mnidx", manifest.heap_sha256)),
            &format!("\"schema_version\":{SNAPSHOT_SCHEMA_VERSION}"),
            &format!("\"schema_version\":{}", SNAPSHOT_SCHEMA_VERSION + 1),
        );

        let err = store
            .load_checked(&manifest.heap_sha256, heap_file.path().to_str().unwrap())
            .unwrap_err();

        assert!(err.to_string().contains("snapshot_schema_mismatch"));
    }

    #[test]
    fn load_checked_detects_stale_source() {
        let store_dir = tempfile::tempdir().unwrap();
        let store = SnapshotStore::new(store_dir.path().to_path_buf());
        let mut heap_file = write_temp_heap(b"pretend hprof bytes v1");
        let graph = make_graph();
        let dominator = build_dominator_tree(&graph);

        let manifest = store
            .save(heap_file.path().to_str().unwrap(), &graph, &dominator)
            .unwrap();

        // Mutate the heap file's bytes after the snapshot was saved.
        heap_file.as_file_mut().set_len(0).unwrap();
        heap_file.write_all(b"different bytes now").unwrap();
        heap_file.flush().unwrap();

        let err = store
            .load_checked(&manifest.heap_sha256, heap_file.path().to_str().unwrap())
            .unwrap_err();

        assert!(err.to_string().contains("snapshot_stale_source"));
    }

    #[test]
    fn load_checked_missing_key_returns_snapshot_not_found() {
        let store_dir = tempfile::tempdir().unwrap();
        let store = SnapshotStore::new(store_dir.path().to_path_buf());
        let heap_file = write_temp_heap(b"pretend hprof bytes");

        let err = store
            .load_checked("does-not-exist", heap_file.path().to_str().unwrap())
            .unwrap_err();

        assert!(err.to_string().contains("snapshot_not_found"));
    }

    #[test]
    fn a_reopened_index_holds_the_same_graph_and_dominator_tree() {
        let store_dir = tempfile::tempdir().unwrap();
        let store = SnapshotStore::new(store_dir.path().to_path_buf());
        let heap_file = write_temp_heap(b"pretend hprof bytes");
        let mut graph = make_graph();
        graph.objects.number_references(|| false);
        let dominator = build_dominator_tree(&graph);
        let manifest = store
            .save(heap_file.path().to_str().unwrap(), &graph, &dominator)
            .unwrap();

        let loaded = store.load(&manifest.heap_sha256).unwrap();

        let bytes = |graph: &ObjectGraph, tree: &DominatorTree| {
            let columns = graph.objects.columns().into_iter().chain(tree.columns());
            columns.map(|c| c.bytes().to_vec()).collect::<Vec<_>>()
        };
        assert_eq!(
            bytes(&loaded.object_graph, &loaded.dominator_tree),
            bytes(&graph, &dominator)
        );
        assert_eq!(loaded.object_graph.gc_roots.len(), 1);
    }

    #[test]
    fn a_cut_off_or_damaged_index_is_corrupt_and_a_miss() {
        let store_dir = tempfile::tempdir().unwrap();
        let store = SnapshotStore::new(store_dir.path().to_path_buf());
        let heap_file = write_temp_heap(b"pretend hprof bytes");
        let heap_path = heap_file.path().to_str().unwrap();
        let graph = make_graph();
        let dominator = build_dominator_tree(&graph);
        let manifest = store.save(heap_path, &graph, &dominator).unwrap();
        let path = store_dir
            .path()
            .join(format!("{}.mnidx", manifest.heap_sha256));
        let whole = fs::read(&path).unwrap();

        // The last array loses a value, then a number points past its array.
        let cut = whole[..whole.len() - 8].to_vec();
        let mut outside = whole.clone();
        let last = outside.len() - 8;
        outside.truncate(last);
        outside.extend_from_slice(&[0xff; 4]);
        for damaged in [cut, outside, whole[..20].to_vec()] {
            fs::write(&path, damaged).unwrap();

            let err = store.load(&manifest.heap_sha256).unwrap_err();

            assert!(err.to_string().contains("snapshot_corrupt"), "{err}");
            assert!(store.find_fresh_for_heap(heap_path).unwrap().is_none());
        }
    }
}
