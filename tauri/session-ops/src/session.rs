use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Mutex, RwLock},
};

use crate::queries::QueryStore;
use crate::{default_snapshot_store_root, default_workflow_store_root, OperationRegistry};
use mnemosyne_core::config::AppConfig;
use mnemosyne_core::{hprof::ObjectGraph, AnalyzeResponse, DominatorTree};

/// Shared heap session state held by a host.
///
/// The parsed `ObjectGraph` and its `DominatorTree` are retained behind
/// `RwLock`s so frontend queries can reuse one analyzed pair while
/// load/unload operations acquire exclusive access.
pub struct HeapSession {
    /// Serializes session mutation (load/unload and field-data cache install)
    /// so epoch/path checks cannot interleave with cache writes.
    pub session_mutation: Mutex<()>,
    pub graph: RwLock<Option<ObjectGraph>>,
    pub dominator: RwLock<Option<DominatorTree>>,
    /// Last analysis response committed with the active heap. Report exports
    /// render this value so they preserve workspace analyzer/provenance facts.
    pub analysis: RwLock<Option<AnalyzeResponse>>,
    pub config: RwLock<AppConfig>,
    pub heap_path: RwLock<Option<String>>,
    /// Opaque source IDs → absolute paths retained only on the native side.
    pub selected_sources: Mutex<HashMap<String, String>>,
    /// The heap chosen in a file of several, by path.
    pub chosen_heaps: Mutex<HashMap<String, u32>>,
    pub operations: OperationRegistry,
    /// Registry query results held for the UI.
    pub queries: QueryStore,
    /// Where saved snapshots and workflows are kept.
    pub snapshot_root: PathBuf,
    pub workflow_root: PathBuf,
}

impl HeapSession {
    pub fn new() -> Self {
        Self {
            session_mutation: Mutex::new(()),
            graph: RwLock::new(None),
            dominator: RwLock::new(None),
            analysis: RwLock::new(None),
            config: RwLock::new(AppConfig::default()),
            heap_path: RwLock::new(None),
            selected_sources: Mutex::new(HashMap::new()),
            chosen_heaps: Mutex::new(HashMap::new()),
            operations: OperationRegistry::default(),
            queries: QueryStore::default(),
            snapshot_root: default_snapshot_store_root(),
            workflow_root: default_workflow_store_root(),
        }
    }
}

impl Default for HeapSession {
    fn default() -> Self {
        Self::new()
    }
}
