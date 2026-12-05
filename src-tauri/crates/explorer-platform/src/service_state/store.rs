#![allow(clippy::disallowed_methods)] // Retire-when: #1638 closed (non-UTF-8 names, ADR 0031)
use super::{model::*, rules::*};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::{de::DeserializeOwned, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
pub struct Store {
    pub(super) root: PathBuf,
    pub(super) limits: Limits,
    pub(super) output_recovery: super::artifacts::OutputRecoveries,
    pub(super) pending_success: super::receipts::PendingSuccess,
    #[cfg(any(test, feature = "test-support"))]
    pub test_fs: std::sync::Arc<super::test_fs::TestFs>,
    #[cfg(any(test, feature = "test-support"))]
    pub(super) fail_next_commit: std::sync::atomic::AtomicBool,
    #[cfg(any(test, feature = "test-support"))]
    pub(super) fail_next_original_sync: std::sync::atomic::AtomicBool,
    #[cfg(any(test, feature = "test-support"))]
    pub(super) pause_output_reservation: std::sync::Mutex<
        Option<(
            std::sync::Arc<std::sync::Barrier>,
            std::sync::Arc<std::sync::Barrier>,
        )>,
    >,
    #[cfg(all(any(test, feature = "test-support"), unix))]
    pub(super) fail_evidence_sync_at: std::sync::Mutex<Option<PathBuf>>,
}
pub(super) fn sql(_: rusqlite::Error) -> crate::error::AppError {
    reject("durable ledger is unavailable or corrupt")
}
pub(super) fn encode<T: Serialize>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|_| reject("record serialization failed"))
}
pub(super) fn decode<T: DeserializeOwned>(value: &str) -> Result<T> {
    if value.len() > 128 * 1024 {
        return Err(reject("record exceeds metadata bound"));
    }
    serde_json::from_str(value).map_err(|_| reject("durable record is malformed or unsupported"))
}
impl Store {
    pub(super) fn checkpoint(&self, name: &'static str) -> Result<()> {
        #[cfg(any(test, feature = "test-support"))]
        {
            self.test_fs.checkpoint(name)?;
        }
        let _ = name;
        Ok(())
    }
    pub fn open(root: PathBuf, limits: Limits) -> Result<Self> {
        crate::native_deadline::check()?;
        if limits.disk_bytes == 0
            || limits.disk_bytes > i64::MAX as u64
            || limits.operations == 0
            || limits.operations > i64::MAX as usize
            || limits.per_consumer == 0
            || limits.per_consumer > limits.operations
        {
            return Err(reject("invalid store limits"));
        }
        let fresh = !root.exists();
        let created_directories: Vec<_> = root
            .ancestors()
            .take_while(|path| !path.exists())
            .map(std::path::Path::to_path_buf)
            .collect();
        if fresh {
            fs::create_dir_all(&root)
                .map_err(|_| reject("could not create private service directory"))?;
        }
        super::artifacts::private_directory(&root)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&root, fs::Permissions::from_mode(0o700))
                .map_err(|_| reject("could not secure service directory"))?;
        }
        let root =
            dunce::canonicalize(&root).map_err(|_| reject("service directory is unreadable"))?;
        let store = Self {
            output_recovery: super::artifacts::output_recovery_for_root(&root),
            #[cfg(any(test, feature = "test-support"))]
            test_fs: super::test_fs::for_root(&root),
            pending_success: super::receipts::pending_success_for_root(&root)?,
            root,
            limits,
            #[cfg(any(test, feature = "test-support"))]
            fail_next_commit: std::sync::atomic::AtomicBool::new(false),
            #[cfg(any(test, feature = "test-support"))]
            fail_next_original_sync: std::sync::atomic::AtomicBool::new(false),
            #[cfg(any(test, feature = "test-support"))]
            pause_output_reservation: Default::default(),
            #[cfg(all(any(test, feature = "test-support"), unix))]
            fail_evidence_sync_at: std::sync::Mutex::new(None),
        };
        let init_path = store.root.join(".initialize.lock");
        super::artifacts::regular_or_missing(&init_path)?;
        let mut options = std::fs::OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY);
        }
        let init = options
            .open(&init_path)
            .map_err(|_| reject("initialization coordination unavailable"))?;
        if !init
            .metadata()
            .map_err(|_| reject("initialization lock unavailable"))?
            .is_file()
        {
            return Err(reject("invalid initialization lock"));
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            match init.try_lock() {
                Ok(()) => break,
                Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => return Err(reject("initialization coordination unavailable")),
            }
        }
        let path = store.root.join("ledger.sqlite");
        let exists = path.exists();
        // A crash between SQLite creating the file and the schema commit leaves
        // an empty database that is first-run, not an unsupported ledger.
        let missing = !exists || store.interrupted_first_run()?;
        if !exists
            && !fresh
            && fs::read_dir(&store.root)
                .map_err(|_| reject("service directory is unreadable"))?
                .filter_map(std::result::Result::ok)
                .any(|entry| entry.file_name() != ".initialize.lock")
        {
            return Err(reject("durable ledger is missing; restore service state"));
        }
        let mut connection = store.connect_with_create(missing)?;
        let version: i64 = connection
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(sql)?;
        if missing {
            let tx = connection
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(sql)?;
            tx.execute_batch("CREATE TABLE operations(consumer TEXT NOT NULL,operation TEXT NOT NULL,owner TEXT NOT NULL,admission TEXT,phase TEXT NOT NULL DEFAULT 'reserved',capture_spec TEXT,captures TEXT,exec_released INTEGER NOT NULL DEFAULT 0,PRIMARY KEY(consumer,operation)); CREATE TABLE artifacts(handle TEXT PRIMARY KEY,consumer TEXT NOT NULL,operation TEXT NOT NULL,kind TEXT NOT NULL,status TEXT NOT NULL,bytes INTEGER NOT NULL,descriptor TEXT,source TEXT,width INTEGER,height INTEGER); CREATE INDEX artifacts_operation ON artifacts(consumer,operation); CREATE TABLE evidence(receipt TEXT PRIMARY KEY,consumer TEXT NOT NULL,operation TEXT NOT NULL,descriptor TEXT NOT NULL,path TEXT NOT NULL,UNIQUE(consumer,operation)); CREATE TABLE roots(package TEXT PRIMARY KEY,path TEXT NOT NULL); PRAGMA user_version=1;").map_err(sql)?;
            tx.commit().map_err(sql)?;
        } else if version != 1 {
            return Err(reject(
                "durable ledger schema is unsupported; update or restore service state",
            ));
        }
        let core_tables: i64 = connection
            .query_row("SELECT count(*) FROM sqlite_schema WHERE type='table' AND name IN('operations','artifacts','evidence','roots')", [], |r| r.get(0))
            .map_err(sql)?;
        if core_tables != 4 {
            return Err(reject("durable ledger core schema is missing or corrupt"));
        }
        let marker: i64 = connection
            .pragma_query_value(None, "application_id", |r| r.get(0))
            .map_err(sql)?;
        let receipt_table: bool = connection
            .query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='provider_receipts')", [], |r| r.get(0))
            .map_err(sql)?;
        if marker == 0 && !receipt_table {
            // Explicit schema-1 extension. The marker and table commit together;
            // once present, a missing receipt table is corruption, never defaults.
            let tx = connection
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(sql)?;
            tx.execute_batch(super::receipts::RECEIPT_TABLE)
                .map_err(sql)?;
            tx.commit().map_err(sql)?;
        } else if !matches!(
            marker,
            super::receipts::RECEIPT_SCHEMA
                | super::intents::INTENT_SCHEMA
                | super::job_store::JOB_SCHEMA
        ) || !receipt_table
        {
            return Err(reject("durable receipt schema is missing or unsupported"));
        }
        let marker: i64 = connection
            .pragma_query_value(None, "application_id", |r| r.get(0))
            .map_err(sql)?;
        let intent_table: bool = connection
            .query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='operation_intents')", [], |r| r.get(0))
            .map_err(sql)?;
        if marker == super::receipts::RECEIPT_SCHEMA && !intent_table {
            let tx = connection
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(sql)?;
            tx.execute_batch(super::intents::INTENT_TABLE)
                .map_err(sql)?;
            tx.commit().map_err(sql)?;
        } else if !matches!(
            marker,
            super::intents::INTENT_SCHEMA | super::job_store::JOB_SCHEMA
        ) || !intent_table
        {
            return Err(reject("durable intent schema is missing or unsupported"));
        }
        let marker: i64 = connection
            .pragma_query_value(None, "application_id", |r| r.get(0))
            .map_err(sql)?;
        let job_tables:i64=connection.query_row("SELECT count(*) FROM sqlite_schema WHERE type='table' AND name IN ('presentation_jobs','presentation_sequence')",[],|r|r.get(0)).map_err(sql)?;
        if marker == super::intents::INTENT_SCHEMA && job_tables == 0 {
            let tx = connection
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(sql)?;
            tx.execute_batch(super::job_store::JOB_TABLE).map_err(sql)?;
            tx.commit().map_err(sql)?;
        } else if marker != super::job_store::JOB_SCHEMA || job_tables != 2 {
            return Err(reject(
                "durable job presentation schema is missing or unsupported",
            ));
        }
        super::job_store::ensure_model_estimate_column(&mut connection)?;
        // Additive and independent of the schema markers: an older host
        // ignores this table, so downgrades stay safe.
        connection
            .execute_batch(super::receipts::DISMISSAL_TABLE)
            .map_err(sql)?;
        super::host_spools::initialize(&connection)?;
        let integrity: String = connection
            .query_row("PRAGMA quick_check", [], |r| r.get(0))
            .map_err(sql)?;
        if integrity != "ok" {
            return Err(reject("durable ledger is corrupt"));
        }
        drop(connection);
        for name in ["bytes", "stages", "leases", "host-spools"] {
            let path = store.root.join(name);
            if !path.exists() {
                fs::create_dir(&path)
                    .map_err(|_| reject("could not create private artifact directory"))?;
            }
            super::artifacts::private_directory(&path)?;
        }
        // SQLite syncs its journal and files; commit newly-created host
        // directory entries too before any admission can be advertised.
        crate::durable_dir::sync(&store.root)
            .map_err(|_| reject("service directory sync failed"))?;
        for directory in created_directories {
            if let Some(parent) = directory.parent() {
                crate::durable_dir::sync(parent)
                    .map_err(|_| reject("service parent directory sync failed"))?;
            }
        }
        // Deserialization is part of startup reconciliation, before claims advertised.
        store.claims()?;
        store.validate_execution_releases()?;
        store.validate_receipts()?;
        store.validate_intents()?;
        store.validate_jobs()?;
        store
            .connect()?
            .prepare("SELECT created_at_ms FROM operations LIMIT 0")
            .map_err(sql)?;
        drop(init);
        // Directory-entry durability is qualified on every supported platform
        // (see crate::durable_dir), so startup recovery and GC run everywhere.
        store.recover_unaccepted()?;
        // Released rows are already durable; a failed byte sweep (e.g. a file
        // held open on Windows) must not take the Store down. It retries on
        // the next sweep.
        if let Err(error) = store.gc() {
            log::warn!("startup artifact sweep deferred: {error}");
        }
        Ok(store)
    }
    /// True only for a ledger that provably never held state: no tables,
    /// `user_version` 0, and nothing else durable in the service directory
    /// (bytes, stages and leases hold no entries). Any doubt fails closed.
    fn interrupted_first_run(&self) -> Result<bool> {
        for name in [
            "ledger.sqlite",
            "ledger.sqlite-wal",
            "ledger.sqlite-shm",
            "ledger.sqlite-journal",
        ] {
            super::artifacts::regular_or_missing(&self.root.join(name))?;
        }
        let entries = fs::read_dir(&self.root)
            .map_err(|_| reject("service directory is unreadable"))?
            .filter_map(std::result::Result::ok);
        for entry in entries {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let inert =
                matches!(
                    name.as_ref(),
                    ".initialize.lock"
                        | "ledger.sqlite"
                        | "ledger.sqlite-wal"
                        | "ledger.sqlite-shm"
                        | "ledger.sqlite-journal"
                ) || (matches!(name.as_ref(), "bytes" | "stages" | "leases" | "host-spools")
                    && fs::read_dir(entry.path()).is_ok_and(|mut d| d.next().is_none()));
            if !inert {
                return Ok(false);
            }
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW;
        let Ok(connection) = open_ledger(&self.root, flags) else {
            return Ok(false);
        };
        let blank = connection
            .query_row(
                "SELECT (SELECT user_version FROM pragma_user_version)=0 AND (SELECT count(*) FROM sqlite_schema)=0",
                [],
                |r| r.get::<_, bool>(0),
            )
            .unwrap_or(false);
        Ok(blank)
    }
    fn connect_with_create(&self, create: bool) -> Result<Connection> {
        crate::native_deadline::check()?;
        super::artifacts::private_directory(&self.root)?;
        for name in [
            "ledger.sqlite",
            "ledger.sqlite-wal",
            "ledger.sqlite-shm",
            "ledger.sqlite-journal",
        ] {
            super::artifacts::regular_or_missing(&self.root.join(name))?;
        }
        let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW;
        if create {
            flags |= OpenFlags::SQLITE_OPEN_CREATE;
        }
        let conn = open_ledger(&self.root, flags)?;
        conn.set_limit(rusqlite::limits::Limit::SQLITE_LIMIT_LENGTH, 256 * 1024)
            .map_err(sql)?;
        conn.set_limit(rusqlite::limits::Limit::SQLITE_LIMIT_SQL_LENGTH, 64 * 1024)
            .map_err(sql)?;
        conn.set_limit(rusqlite::limits::Limit::SQLITE_LIMIT_COLUMN, 64)
            .map_err(sql)?;
        conn.busy_timeout(crate::native_deadline::remaining(Duration::from_secs(3))?)
            .map_err(sql)?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(sql)?;
        conn.pragma_update(None, "synchronous", "FULL")
            .map_err(sql)?;
        Ok(conn)
    }
    /// Failure injection for cross-module recovery tests: the next durable
    /// transaction is rolled back after its work, before commit.
    #[cfg(any(test, feature = "test-support"))]
    pub fn fail_next_write(&self) {
        self.fail_next_commit
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn clear_write_failure(&self) {
        self.fail_next_commit
            .store(false, std::sync::atomic::Ordering::Relaxed);
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn fail_next_original_sync(&self) {
        self.fail_next_original_sync
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }
    /// Holds an artifact's IO lease, as a concurrent reader would, so tests
    /// can observe deferred byte collection.
    #[cfg(any(test, feature = "test-support"))]
    pub fn hold_artifact_io(&self, handle: &str) -> Result<super::artifacts::ArtifactLease<'_>> {
        self.lease(handle)
    }
    pub(super) fn connect(&self) -> Result<Connection> {
        let conn = self.connect_with_create(false)?;
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(sql)?;
        let marker: i64 = conn
            .pragma_query_value(None, "application_id", |r| r.get(0))
            .map_err(sql)?;
        if version != 1 || marker != super::job_store::JOB_SCHEMA {
            return Err(reject("durable ledger schema is unsupported"));
        }
        Ok(conn)
    }
    pub(super) fn transaction<T>(
        &self,
        work: impl FnOnce(&rusqlite::Transaction) -> Result<T>,
    ) -> Result<T> {
        let mut conn = self.connect()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(sql)?;
        let result = work(&tx)?;
        #[cfg(any(test, feature = "test-support"))]
        if self
            .fail_next_commit
            .swap(false, std::sync::atomic::Ordering::Relaxed)
        {
            return Err(reject("injected metadata commit failure"));
        }
        tx.commit().map_err(sql)?;
        Ok(result)
    }
    pub(super) fn record(conn: &Connection, consumer: &str, op: &str) -> Result<Option<Admission>> {
        let row: Option<(Option<String>, String, String)> = conn
            .query_row(
                "SELECT CASE WHEN admission IS NULL THEN NULL WHEN length(CAST(admission AS BLOB))<=131072 THEN admission ELSE '' END,CASE WHEN length(CAST(owner AS BLOB))<=4096 THEN owner ELSE '' END,CASE WHEN length(CAST(phase AS BLOB))<=32 THEN phase ELSE '' END FROM operations WHERE consumer=?1 AND operation=?2",
                params![consumer, op],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(sql)?;
        let Some((raw, owner, stored_phase)) = row else {
            return Ok(None);
        };
        let owner: PackageGeneration = decode(&owner)?;
        generation(&owner)?;
        if owner.package_id != consumer {
            return Err(reject("durable operation owner conflicts with its key"));
        }
        let Some(raw) = raw else {
            if !matches!(stored_phase.as_str(), "reserved" | "released") {
                return Err(reject("durable admission record is missing"));
            }
            return Ok(None);
        };
        let a: Admission = decode(&raw)?;
        persisted(&a)?;
        if a.operation_id != op
            || a.consumer.package_id != consumer
            || !same_owner(&owner, &a.consumer)
            || phase(a.phase) != stored_phase
        {
            return Err(reject(
                "durable admission conflicts with its key, owner or phase",
            ));
        }
        Ok(Some(a))
    }
    /// Fence the exact retired incarnation durably before its workers can
    /// cross the final removal sweep. Existing records remain readable for
    /// compatible recovery; old workers cannot create new custody or jobs.
    pub fn retire_generation(&self, owner: &PackageGeneration) -> Result<()> {
        generation(owner)?;
        self.transaction(|tx| { tx.execute("INSERT OR IGNORE INTO retired_generations(package,digest,incarnation)VALUES(?1,?2,?3)",params![owner.package_id,owner.digest,owner.incarnation as i64]).map_err(sql)?; Ok(()) })
    }
    pub fn retire_package_generations(
        &self,
        package: &str,
        native: Option<&PackageGeneration>,
    ) -> Result<()> {
        let mut generations = Vec::new();
        if let Some(native) = native {
            generation(native)?;
            generations.push(native.clone());
        }
        let conn = self.connect()?;
        let mut query = conn
            .prepare("SELECT consumer,operation,owner FROM operations")
            .map_err(sql)?;
        let rows = query
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(sql)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(sql)?;
        for (consumer, op, owner) in rows {
            generations.push(decode::<PackageGeneration>(&owner)?);
            if let Some(a) = Self::record(&conn, &consumer, &op)? {
                generations.extend([a.consumer, a.provider]);
            }
        }
        generations.extend(self.jobs_in(&conn)?.into_iter().map(|j| j.owner));
        drop(query);
        drop(conn);
        self.transaction(|tx| {
            for owner in generations.iter().filter(|g|g.package_id == package) {
                generation(owner)?;
                tx.execute("INSERT OR IGNORE INTO retired_generations(package,digest,incarnation)VALUES(?1,?2,?3)",params![owner.package_id,owner.digest,owner.incarnation as i64]).map_err(sql)?;
            }
            Ok(())
        })
    }
    pub(super) fn generation_admitted(conn: &Connection, owner: &PackageGeneration) -> Result<()> {
        let retired: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM retired_generations WHERE package=?1 AND digest=?2 AND incarnation=?3)",params![owner.package_id,owner.digest,owner.incarnation as i64],|r|r.get(0)).map_err(sql)?;
        if retired {
            Err(reject("plugin incarnation was retired"))
        } else {
            Ok(())
        }
    }
    pub fn get(&self, consumer: &str, op: &str) -> Result<Option<Admission>> {
        if !identity(consumer) || !identity(op) {
            return Err(reject("invalid operation identity"));
        }
        Self::record(&self.connect()?, consumer, op)
    }
    pub(super) fn persist(conn: &Connection, a: &Admission) -> Result<()> {
        persisted(a)?;
        conn.execute(
            "UPDATE operations SET admission=?3,phase=?4 WHERE consumer=?1 AND operation=?2",
            params![
                a.consumer.package_id,
                a.operation_id,
                encode(a)?,
                phase(a.phase)
            ],
        )
        .map_err(sql)?;
        Ok(())
    }
    pub(super) fn quota(
        &self,
        conn: &Connection,
        consumer: &str,
        additional_bytes: u64,
        new_operation: bool,
    ) -> Result<()> {
        let bytes: i64 = conn
            .query_row("SELECT (SELECT coalesce(sum(bytes),0) FROM artifacts)+(SELECT coalesce(sum(bytes),0) FROM host_spools)", [], |r| {
                r.get(0)
            })
            .map_err(sql)?;
        if u64::try_from(bytes)
            .map_err(|_| reject("negative artifact reservation"))?
            .checked_add(additional_bytes)
            .is_none_or(|n| n > self.limits.disk_bytes)
        {
            return Err(crate::error::AppError::Service {
                code: "storage_full".into(),
                message: "AI image storage is full; recovery will retry when capacity is available"
                    .into(),
            });
        }
        if new_operation {
            let (global, local): (i64, i64) = conn
                .query_row("SELECT count(*),coalesce(sum(consumer=?1),0) FROM operations WHERE phase!='released' AND exec_released=0", [consumer], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .map_err(sql)?;
            if global >= self.limits.operations as i64 || local >= self.limits.per_consumer as i64 {
                // A terminal unknown outcome keeps its execution claim, and so its
                // slot, until the user stops its recovery (plan §7.3, §21).
                return Err(reject(
                    "operation capacity reached; wait for running AI work to finish",
                ));
            }
        }
        Ok(())
    }
    pub fn reserve(&self, a: Admission) -> Result<Admission> {
        self.reserve_with_intent(a, None)
    }
    pub(super) fn reserve_with_intent(
        &self,
        a: Admission,
        semantic: Option<&str>,
    ) -> Result<Admission> {
        admission(&a)?;
        if semantic.is_some_and(|value| !digest(value)) {
            return Err(reject("invalid semantic intent digest"));
        }
        self.transaction(|tx| {
            if let Some(old) = Self::record(tx, &a.consumer.package_id, &a.operation_id)? {
                if old.fingerprint != a.fingerprint
                    || !same_owner(&old.consumer, &a.consumer)
                    || !same_owner(&old.provider, &a.provider)
                    || old.target != a.target
                    || !(if semantic.is_some() { super::intents::same_input_content(&old.inputs, &a.inputs) } else { old.inputs == a.inputs })
                {
                    return Err(reject("operation ID conflicts with its original request"));
                }
                if old.phase == AdmissionPhase::Reserved && (old.consumer != a.consumer || old.provider != a.provider) {
                    return Err(reject("preparation owner expired; create a new operation ID"));
                }
                if let Some(semantic) = semantic {
                    super::intents::attach_or_match(tx, &old, semantic)?;
                }
                return Ok(old);
            }
            Self::generation_admitted(tx,&a.consumer)?;
            Self::generation_admitted(tx,&a.provider)?;
            let owner: Option<String> = tx
                .query_row("SELECT owner FROM operations WHERE consumer=?1 AND operation=?2", params![a.consumer.package_id, a.operation_id], |r| r.get(0))
                .optional()
                .map_err(sql)?;
            if owner.is_some() {
                let phase: String = tx
                    .query_row("SELECT phase FROM operations WHERE consumer=?1 AND operation=?2", params![a.consumer.package_id, a.operation_id], |r| r.get(0))
                    .map_err(sql)?;
                if phase == "released" {
                    return Err(reject("released preparation ID cannot be reused"));
                }
            }
            if let Some(owner) = &owner {
                if decode::<PackageGeneration>(owner)? != a.consumer {
                    return Err(reject("preparation owner expired; create a new operation ID"));
                }
            }
            self.quota(tx, &a.consumer.package_id, 100 * 1024 * 1024, owner.is_none())?;
            for input in &a.inputs {
                self.exact_artifact(tx, &a.consumer.package_id, &a.operation_id, input, "input")?;
            }
            if owner.is_none() {
                tx.execute("INSERT INTO operations(consumer,operation,owner,created_at_ms)VALUES(?1,?2,?3,CAST(strftime('%s','now') AS INTEGER)*1000)", params![a.consumer.package_id, a.operation_id, encode(&a.consumer)?])
                    .map_err(sql)?;
            }
            let handle = super::artifacts::opaque_id()?;
            tx.execute(
                "INSERT INTO artifacts(handle,consumer,operation,kind,status,bytes)VALUES(?1,?2,?3,'output','reserved',?4)",
                params![handle, a.consumer.package_id, a.operation_id, 100 * 1024 * 1024i64],
            )
            .map_err(sql)?;
            Self::persist(tx, &a)?;
            if let Some(semantic) = semantic {
                super::intents::attach_or_match(tx, &a, semantic)?;
            }
            Ok(a.clone())
        })
    }
    pub(super) fn exact_artifact(
        &self,
        conn: &Connection,
        consumer: &str,
        op: &str,
        d: &ArtifactDescriptor,
        kind: &str,
    ) -> Result<()> {
        descriptor(d)?;
        let record: Option<(String, String)> = conn
            .query_row(
                "SELECT descriptor,status FROM artifacts WHERE handle=?1 AND consumer=?2 AND operation=?3 AND kind=?4",
                params![d.handle, consumer, op, kind],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(sql)?;
        if record.is_none_or(|(raw, status)| {
            status != "sealed" || decode::<ArtifactDescriptor>(&raw).ok().as_ref() != Some(d)
        }) {
            return Err(reject(
                "artifact descriptor or ownership does not match durable metadata",
            ));
        }
        Ok(())
    }
    pub fn verify_consumer(&self, caller: &PackageGeneration, op: &str) -> Result<Admission> {
        generation(caller)?;
        let a = self
            .get(&caller.package_id, op)?
            .ok_or_else(|| reject("operation is not admitted"))?;
        if !same_owner(&a.consumer, caller) {
            return Err(reject("consumer generation does not own this operation"));
        }
        Ok(a)
    }
    pub fn verify_provider(
        &self,
        caller: &PackageGeneration,
        consumer: &str,
        op: &str,
    ) -> Result<Admission> {
        generation(caller)?;
        let a = self
            .get(consumer, op)?
            .ok_or_else(|| reject("operation is not admitted"))?;
        if !same_owner(&a.provider, caller) {
            return Err(reject("provider generation does not own this operation"));
        }
        Ok(a)
    }
    fn change(
        &self,
        caller: &PackageGeneration,
        consumer: &str,
        op: &str,
        to: AdmissionPhase,
        provider: bool,
    ) -> Result<Admission> {
        self.transaction(|tx| {
            let mut a = Self::record(tx, consumer, op)?
                .ok_or_else(|| reject("operation is not admitted"))?;
            if !same_owner(if provider { &a.provider } else { &a.consumer }, caller) {
                return Err(reject("operation owner does not match"));
            }
            transition(a.phase, to)?;
            a.phase = to;
            Self::persist(tx, &a)?;
            Ok(a)
        })
    }
    /// Exactly one caller may persist the dispatch boundary. All later callers
    /// must reconcile the existing operation rather than repeat provider start.
    pub fn claim_forwarding(
        &self,
        caller: &PackageGeneration,
        op: &str,
    ) -> Result<(Admission, bool)> {
        self.transaction(|tx| {
            let mut a = Self::record(tx, &caller.package_id, op)?
                .ok_or_else(|| reject("operation is not admitted"))?;
            if !same_owner(&a.consumer, caller) {
                return Err(reject("operation owner does not match"));
            }
            let released: bool = tx
                .query_row(
                    "SELECT exec_released FROM operations WHERE consumer=?1 AND operation=?2",
                    params![caller.package_id, op],
                    |r| r.get(0),
                )
                .map_err(sql)?;
            if released {
                return Err(reject("settled execution cannot be forwarded"));
            }
            if a.phase != AdmissionPhase::Reserved {
                return Ok((a, false));
            }
            if &a.consumer != caller {
                return Err(reject(
                    "preparation owner expired; create a new operation ID",
                ));
            }
            Self::generation_admitted(tx, &a.consumer)?;
            Self::generation_admitted(tx, &a.provider)?;
            a.phase = AdmissionPhase::Forwarding;
            Self::persist(tx, &a)?;
            Ok((a, true))
        })
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn forwarding(&self, caller: &PackageGeneration, op: &str) -> Result<Admission> {
        self.claim_forwarding(caller, op).map(|(a, _)| a)
    }
    pub fn accepted(
        &self,
        provider: &PackageGeneration,
        consumer: &str,
        op: &str,
    ) -> Result<Admission> {
        self.change(provider, consumer, op, AdmissionPhase::Accepted, true)
    }
    pub fn mark_attention(
        &self,
        provider: &PackageGeneration,
        consumer: &str,
        op: &str,
    ) -> Result<Admission> {
        self.transaction(|tx| {
            let mut a = Self::record(tx, consumer, op)?
                .ok_or_else(|| reject("operation is not admitted"))?;
            if !same_owner(&a.provider, provider)
                || !matches!(
                    a.phase,
                    AdmissionPhase::Forwarding | AdmissionPhase::Accepted
                )
            {
                return Err(reject(
                    "attention requires an unresolved provider-owned operation",
                ));
            }
            a.needs_attention = true;
            Self::persist(tx, &a)?;
            Ok(a)
        })
    }
    pub fn terminal(
        &self,
        provider: &PackageGeneration,
        consumer: &str,
        op: &str,
        output: Option<ArtifactDescriptor>,
        needs_attention: bool,
    ) -> Result<Admission> {
        self.transaction(|tx| {
            let mut a = Self::record(tx, consumer, op)?
                .ok_or_else(|| reject("operation is not admitted"))?;
            if !same_owner(&a.provider, provider) {
                return Err(reject("provider owner does not match"));
            }
            if a.phase == AdmissionPhase::Released {
                if a.output != output || a.needs_attention != needs_attention {
                    return Err(reject("terminal outcome conflicts with durable evidence"));
                }
                return Ok(a);
            }
            if a.phase == AdmissionPhase::Terminal {
                if a.output != output {
                    // Delivery may recover locally after a succeeded receipt
                    // whose bytes were initially unavailable. Never replace a
                    // pinned output or restore a disposed operation.
                    if a.output.is_some() || output.is_none() {
                        return Err(reject("terminal output conflicts with durable evidence"));
                    }
                    self.exact_artifact(tx, consumer, op, output.as_ref().unwrap(), "output")?;
                }
                if needs_attention && !a.needs_attention {
                    return Err(reject("terminal attention conflicts with durable evidence"));
                }
                a.output = output;
                a.needs_attention = needs_attention;
                Self::persist(tx, &a)?;
                return Ok(a);
            }
            transition(a.phase, AdmissionPhase::Terminal)?;
            if let Some(output) = &output {
                self.exact_artifact(tx, consumer, op, output, "output")?;
            }
            a.phase = AdmissionPhase::Terminal;
            a.output = output;
            a.needs_attention = needs_attention;
            Self::persist(tx, &a)?;
            Ok(a)
        })
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn release_execution_after_attention(
        &self,
        provider: &PackageGeneration,
        consumer: &str,
        op: &str,
        no_live_worker: bool,
    ) -> Result<Admission> {
        self.stop_recovery(provider, consumer, op, no_live_worker)
            .map(|(admission, _)| admission)
    }
    pub fn stop_recovery(
        &self,
        provider: &PackageGeneration,
        consumer: &str,
        op: &str,
        no_live_worker: bool,
    ) -> Result<(Admission, Option<super::job::JobRecord>)> {
        self.transaction(|tx| {
            let a = Self::record(tx, consumer, op)?.ok_or_else(|| reject("operation is not admitted"))?;
            if !same_owner(&a.provider, provider) || a.phase != AdmissionPhase::Terminal || !a.needs_attention || a.output.is_some() || !no_live_worker {
                return Err(reject("execution cannot be released without needs-attention and worker termination proof"));
            }
            tx.execute("UPDATE operations SET exec_released=1 WHERE consumer=?1 AND operation=?2", params![consumer, op]).map_err(sql)?;
            let job=self.stop_job_in(tx,consumer,op)?;
            Ok((a,job))
        })
    }
    pub fn release(
        &self,
        provider: &PackageGeneration,
        consumer: &str,
        op: &str,
        disposition: &str,
        receipt: Option<&str>,
    ) -> Result<Admission> {
        let a = self.transaction(|tx| {
            let mut a = Self::record(tx, consumer, op)?
                .ok_or_else(|| reject("operation is not admitted"))?;
            if !same_owner(&a.provider, provider)
                || !matches!(disposition, "acquired" | "discarded")
            {
                return Err(reject("invalid handoff authority or disposition"));
            }
            let delivery = Self::terminal_delivery_at(tx, &a)?;
            match (disposition, &delivery) {
                ("acquired", super::receipts::TerminalDelivery::Acquired(id))
                    if Some(id.as_str()) == receipt => {}
                ("acquired", _) => {
                    return Err(reject("acquisition receipt does not prove this output"))
                }
                ("discarded", super::receipts::TerminalDelivery::Acquired(_)) => {
                    return Err(reject("acquired output cannot be discarded"))
                }
                _ if receipt.is_some() => {
                    return Err(reject("discard cannot use an acquisition receipt"))
                }
                _ => (),
            }
            if a.phase == AdmissionPhase::Released {
                if a.disposition.as_deref() == Some(disposition)
                    && a.transfer_receipt.as_deref() == receipt
                {
                    return Ok(a);
                }
                // Repair a legacy discarded tombstone only with committed
                // acquisition proof. Every other tombstone remains immutable.
                if !matches!(delivery, super::receipts::TerminalDelivery::Acquired(_)) {
                    return Err(reject("handoff disposition conflicts with its tombstone"));
                }
            } else if a.phase != AdmissionPhase::Terminal {
                return Err(reject("only terminal handoffs may be released"));
            }
            a.phase = AdmissionPhase::Released;
            a.disposition = Some(disposition.into());
            a.transfer_receipt = receipt.map(str::to_owned);
            Self::persist(tx, &a)?;
            Ok(a)
        })?;
        self.collect_released(consumer, op)?;
        Ok(a)
    }
    /// Old consumers do not understand retained shared-operation links. Even
    /// explicitly stopped unknown outcomes must keep that history intact.
    pub fn legacy_consumer_compatible(&self, package: &str) -> Result<bool> {
        let retained: bool = self.connect()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM operations WHERE consumer=?1 AND admission IS NOT NULL AND phase!='released')",
            [package], |row| row.get(0),
        ).map_err(sql)?;
        Ok(!retained)
    }
    /// Complete participant inventory for lifecycle changes and replacement
    /// recovery, including Released admissions and execution-released rows.
    pub fn package_operations(&self, package: &str) -> Result<Vec<Admission>> {
        let conn = self.connect()?;
        let mut query = conn
            .prepare("SELECT consumer,operation FROM operations WHERE admission IS NOT NULL")
            .map_err(sql)?;
        let rows = query
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(sql)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(sql)?;
        rows.into_iter()
            .filter_map(|(consumer, op)| match Self::record(&conn, &consumer, &op) {
                Ok(Some(a))
                    if a.consumer.package_id == package || a.provider.package_id == package =>
                {
                    Some(Ok(a))
                }
                Err(e) => Some(Err(e)),
                _ => None,
            })
            .collect()
    }
    pub fn retained_operations(&self) -> Result<Vec<(Admission, u64, bool)>> {
        let conn = self.connect()?;
        let mut query=conn.prepare("SELECT consumer,operation,created_at_ms,exec_released FROM operations WHERE admission IS NOT NULL AND phase!='released' ORDER BY created_at_ms DESC LIMIT 128").map_err(sql)?;
        let rows = query
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })
            .map_err(sql)?;
        let mut result = Vec::new();
        for row in rows {
            let (consumer, operation, created, released) = row.map_err(sql)?;
            if created < 0 || !matches!(released, 0 | 1) {
                return Err(reject("invalid operation retention metadata"));
            }
            let a = Self::record(&conn, &consumer, &operation)?
                .ok_or_else(|| reject("missing retained operation"))?;
            result.push((a, created as u64, released != 0));
        }
        Ok(result)
    }
    pub fn auto_settlement_operations(&self) -> Result<Vec<(Admission, u64, bool)>> {
        let conn = self.connect()?;
        // A stale release disposition must not hide verified delivery, even
        // when its presentation is already terminal. Once repaired, these rows
        // leave the sweep rather than retrying an unavailable provider forever.
        let mut query = conn.prepare(
            "SELECT consumer,operation,created_at_ms,exec_released FROM operations
             WHERE admission IS NOT NULL AND (
               phase!='released'
               OR EXISTS(
                 SELECT 1 FROM presentation_jobs j
                 WHERE j.owner=operations.consumer AND j.operation=operations.operation AND (
                   json_extract(j.record,'$.state') IN ('accepting','running','recovering','needs_attention')
                   OR (json_extract(j.record,'$.error') IS NULL AND json_extract(j.record,'$.state')='error')
                   OR (json_extract(j.record,'$.state') IN ('discarded','error','cancelled')
                     AND EXISTS(SELECT 1 FROM evidence e WHERE e.consumer=operations.consumer AND e.operation=operations.operation))
                 )
               )
               OR EXISTS(
                 SELECT 1 FROM evidence e
                 WHERE e.consumer=operations.consumer AND e.operation=operations.operation AND (
                   json_extract(admission,'$.disposition') IS NOT 'acquired'
                   OR json_extract(admission,'$.transferReceipt') IS NOT e.receipt
                   OR json_extract(admission,'$.needsAttention')=1
                   OR EXISTS(SELECT 1 FROM provider_receipts p
                     WHERE p.consumer=operations.consumer AND p.operation=operations.operation
                       AND json_extract(p.status,'$.execution.state')='succeeded'
                       AND json_extract(p.status,'$.delivery.state')!='acquired')
                 )
               )
             ) ORDER BY created_at_ms ASC",
        ).map_err(sql)?;
        let rows = query
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })
            .map_err(sql)?;
        let mut result = Vec::new();
        for row in rows {
            let (consumer, operation, created, released) = row.map_err(sql)?;
            if created < 0 || !matches!(released, 0 | 1) {
                return Err(reject("invalid operation retention metadata"));
            }
            let a = Self::record(&conn, &consumer, &operation)?
                .ok_or_else(|| reject("missing retained operation"))?;
            let dismissed: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM dismissed_operations d WHERE d.consumer=?1 AND d.operation=?2 AND d.revision=coalesce((SELECT revision FROM provider_receipts p WHERE p.consumer=?1 AND p.operation=?2),0))", params![consumer, operation], |r| r.get(0)).map_err(sql)?;
            if released != 0
                && dismissed
                && !self.retained_output_at(&conn, &consumer, &operation)?
                && !self.has_unbound_host_output(&a.provider)?
                && !self.has_operation_unbound_host_output(&consumer, &operation)?
            {
                continue;
            }
            result.push((a, created as u64, released != 0));
        }
        // An authoritative success can precede a failed receipt transaction.
        // Its session witness overrides the old no-output settlement marker.
        for (consumer, operation) in self.pending_success_keys()? {
            if result
                .iter()
                .any(|(a, _, _)| a.consumer.package_id == consumer && a.operation_id == operation)
            {
                continue;
            }
            if let Some(a) = Self::record(&conn, &consumer, &operation)? {
                if a.phase != AdmissionPhase::Released {
                    let (created, released): (i64, bool) = conn.query_row(
                        "SELECT created_at_ms,exec_released FROM operations WHERE consumer=?1 AND operation=?2",
                        params![consumer, operation], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql)?;
                    result.push((
                        a,
                        u64::try_from(created)
                            .map_err(|_| reject("invalid operation retention metadata"))?,
                        released,
                    ));
                }
            }
        }
        Ok(result)
    }
    /// Receipt revision the user dismissed this operation at, if any.
    pub fn dismissed_revision(&self, consumer: &str, operation: &str) -> Result<Option<u64>> {
        let value: Option<i64> = self
            .connect()?
            .query_row(
                "SELECT revision FROM dismissed_operations WHERE consumer=?1 AND operation=?2",
                params![consumer, operation],
                |r| r.get(0),
            )
            .optional()
            .map_err(sql)?;
        value
            .map(|v| u64::try_from(v).map_err(|_| reject("invalid dismissal revision")))
            .transpose()
    }
    pub fn execution_released(&self, consumer: &str, operation: &str) -> Result<bool> {
        self.connect()?
            .query_row(
                "SELECT exec_released FROM operations WHERE consumer=?1 AND operation=?2",
                params![consumer, operation],
                |r| r.get::<_, i64>(0),
            )
            .map_err(sql)
            .and_then(|value| {
                if matches!(value, 0 | 1) {
                    Ok(value != 0)
                } else {
                    Err(reject("invalid execution retention flag"))
                }
            })
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn busy(&self, package: &str) -> Result<bool> {
        if self.snapshot_jobs()?.jobs.iter().any(|j| {
            j.owner.package_id == package
                && !j.state.terminal()
                && !matches!(
                    j.phase.as_deref(),
                    Some("stopped" | "provider_result_discarded")
                )
        }) {
            return Ok(true);
        }
        if self
            .claims()?
            .iter()
            .any(|a| a.consumer.package_id == package || a.provider.package_id == package)
        {
            return Ok(true);
        }
        let conn = self.connect()?;
        let count: i64 = conn
            .query_row("SELECT count(*) FROM operations WHERE consumer=?1 AND admission IS NULL AND phase!='released'", [package], |r| r.get(0))
            .map_err(sql)?;
        Ok(count > 0)
    }
    pub fn claims(&self) -> Result<Vec<Admission>> {
        let conn = self.connect()?;
        let mut query = conn
            .prepare("SELECT consumer,operation,exec_released FROM operations WHERE (admission IS NOT NULL AND ((phase!='released' AND (exec_released=0 OR json_extract(admission,'$.output') IS NOT NULL)) OR json_extract(admission,'$.phase') IS NOT phase)) OR exec_released NOT IN(0,1)")
            .map_err(sql)?;
        let rows = query
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, bool>(2)?,
                ))
            })
            .map_err(sql)?;
        let mut claims = Vec::new();
        for row in rows {
            let (consumer, op, released) = row.map_err(sql)?;
            if let Some(a) = Self::record(&conn, &consumer, &op)? {
                if a.phase != AdmissionPhase::Released && (!released || a.output.is_some()) {
                    claims.push(a);
                }
            }
        }
        for (consumer, operation) in self.pending_success_keys()? {
            if claims
                .iter()
                .any(|a| a.consumer.package_id == consumer && a.operation_id == operation)
            {
                continue;
            }
            if let Some(a) = Self::record(&conn, &consumer, &operation)? {
                if a.phase != AdmissionPhase::Released {
                    claims.push(a);
                }
            }
        }
        Ok(claims)
    }
    pub(super) fn preparation_owner(
        conn: &Connection,
        consumer: &str,
        op: &str,
    ) -> Result<Option<PackageGeneration>> {
        if !identity(consumer) || !identity(op) {
            return Err(reject("invalid preparation identity"));
        }
        let row: Option<(String, String)> = conn
            .query_row(
                "SELECT owner,phase FROM operations WHERE consumer=?1 AND operation=?2",
                params![consumer, op],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(sql)?;
        let Some((owner, stored_phase)) = row else {
            return Ok(None);
        };
        let admission = Self::record(conn, consumer, op)?;
        if stored_phase != "reserved" {
            return Ok(None);
        }
        // Once reserved, Admission.consumer is the current live owner. The
        // snapshot's original owner remains evidence, and may have a previous
        // incarnation after a same-package/digest local replay.
        let owner = match admission {
            Some(a) => a.consumer,
            None => decode(&owner)?,
        };
        generation(&owner)?;
        Ok(Some(owner))
    }
    pub(super) fn preparation_rows(&self) -> Result<Vec<(String, PackageGeneration)>> {
        let conn = self.connect()?;
        let mut query = conn
            .prepare("SELECT consumer,operation FROM operations WHERE phase='reserved'")
            .map_err(sql)?;
        let keys = query
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(sql)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(sql)?;
        let mut rows = Vec::new();
        for (consumer, op) in keys {
            if let Some(owner) = Self::preparation_owner(&conn, &consumer, &op)? {
                rows.push((op, owner));
            }
        }
        Ok(rows)
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn list_preparations(&self) -> Result<Vec<PackageGeneration>> {
        let mut owners = Vec::new();
        for (_, owner) in self.preparation_rows()? {
            if !owners.contains(&owner) {
                owners.push(owner);
            }
        }
        Ok(owners)
    }
    pub fn register_consumer_root(&self, package: &str, path: PathBuf) -> Result<()> {
        if !identity(package) {
            return Err(reject("invalid consumer package"));
        }
        let path = super::artifacts::canonical_regular_directory(&path)?;
        if path.starts_with(&self.root) || self.root.starts_with(&path) {
            return Err(reject(
                "consumer storage must be separate from host service state",
            ));
        }
        self.transaction(|tx| {
            tx.execute("INSERT INTO roots(package,path)VALUES(?1,?2)ON CONFLICT(package)DO UPDATE SET path=excluded.path", params![package, path.to_string_lossy()])
                .map_err(sql)?;
            Ok(())
        })
    }
    pub fn release_unaccepted(&self, caller: &PackageGeneration, op: &str) -> Result<bool> {
        let released = self.transaction(|tx| {
            let row: Option<(String, String)> = tx
                .query_row(
                    "SELECT owner,phase FROM operations WHERE consumer=?1 AND operation=?2",
                    params![caller.package_id, op],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(sql)?;
            let Some((owner, phase)) = row else {
                return Ok(false);
            };
            if !same_owner(&decode::<PackageGeneration>(&owner)?, caller)
                || !matches!(phase.as_str(), "reserved" | "released")
            {
                return Err(reject("forwarded operations cannot release preparations"));
            }
            if let Some(mut a) = Self::record(tx, &caller.package_id, op)? {
                if a.phase == AdmissionPhase::Released {
                    if a.disposition.as_deref() != Some("never_forwarded") {
                        return Err(reject("forwarded handoff cannot release preparations"));
                    }
                    return Ok(true);
                }
                a.phase = AdmissionPhase::Released;
                a.disposition = Some("never_forwarded".into());
                Self::persist(tx, &a)?;
            } else {
                tx.execute(
                    "UPDATE operations SET phase='released' WHERE consumer=?1 AND operation=?2",
                    params![caller.package_id, op],
                )
                .map_err(sql)?;
            }
            Ok(true)
        })?;
        self.collect_released(&caller.package_id, op)?;
        Ok(released)
    }
}

impl Store {
    pub fn verify_acquisition(
        &self,
        consumer: &PackageGeneration,
        op: &str,
        output_sha256: &str,
        receipt: &str,
    ) -> Result<()> {
        let a = self.verify_consumer(consumer, op)?;
        if !matches!(a.phase, AdmissionPhase::Terminal | AdmissionPhase::Released)
            || a.output.as_ref().is_none_or(|d| d.sha256 != output_sha256)
        {
            return Err(reject("receipt does not refer to this terminal output"));
        }
        Self::verify_acquisition_at(&self.connect()?, &a, receipt)
    }
    pub(super) fn verify_acquisition_at(
        conn: &Connection,
        a: &Admission,
        receipt: &str,
    ) -> Result<()> {
        let record: Option<(String, String)> = conn
            .query_row(
                "SELECT receipt,descriptor FROM evidence WHERE consumer=?1 AND operation=?2",
                params![a.consumer.package_id, a.operation_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(sql)?;
        let Some((id, raw)) = record else {
            return Err(reject("acquisition receipt or output identity is invalid"));
        };
        if id != receipt || Some(decode::<ArtifactDescriptor>(&raw)?) != a.output {
            return Err(reject("acquisition receipt or output identity is invalid"));
        }
        Ok(())
    }
}

/// Every ledger connection goes through here. The WAL and wal-index are kept
/// when the last connection closes: each connect stats those sidecars to refuse
/// links, and if SQLite deleted them on close, a concurrent connect on Windows
/// could observe a delete-pending file, which reads as access denied rather
/// than missing. `journal_size_limit=0` truncates the kept WAL on that close,
/// so no stale frames outlive it (a restored `ledger.sqlite` is never
/// overwritten by an old journal) and reconnecting replays nothing.
fn open_ledger(root: &Path, flags: OpenFlags) -> Result<Connection> {
    let conn = Connection::open_with_flags(root.join("ledger.sqlite"), flags).map_err(sql)?;
    let mut on: std::ffi::c_int = 1;
    // SAFETY: the handle is live for `conn`'s lifetime, "main" is a valid
    // NUL-terminated schema name, and PERSIST_WAL takes a pointer to an int
    // that outlives the call.
    let code = unsafe {
        rusqlite::ffi::sqlite3_file_control(
            conn.handle(),
            c"main".as_ptr(),
            rusqlite::ffi::SQLITE_FCNTL_PERSIST_WAL,
            (&raw mut on).cast(),
        )
    };
    if code != rusqlite::ffi::SQLITE_OK {
        return Err(reject(
            "could not keep the ledger journal across connections",
        ));
    }
    conn.pragma_update(None, "journal_size_limit", 0)
        .map_err(sql)?;
    Ok(conn)
}
