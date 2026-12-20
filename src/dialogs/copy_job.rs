//! A cancellable, progress-reporting file/directory copy — or move — of one or
//! more top-level entries (a marked set is one job).
//!
//! Every source tree is scanned up front into a flat list of operations (make
//! directory, copy file, recreate symlink) so the total byte count is known.
//! `pump(max_bytes)` then performs a bounded slice of work per call, letting the
//! caller redraw a progress bar and poll for a cancel key between slices.
//!
//! When `is_move` is set the source trees are removed once the copy completes
//! successfully; this is how a cross-filesystem move is carried out (a
//! same-filesystem move is an instant rename handled by `App`, never reaching
//! this type). A cancelled or failed job leaves the sources untouched and
//! removes only the partially-written destination — destinations already
//! completed stay in place.

use std::fs::{self, File, Permissions};
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};

use crate::utils::{fs_util, paths};

enum Op {
    MakeDir { dst: String },
    Symlink { target: String, dst: String },
    CopyFile { src: String, dst: String, perm: u32 },
}

const CHUNK_SIZE: usize = 256 * 1024;

/// One top-level entry being copied: where it comes from, where it lands, and
/// where its operations start in `ops` (so cancel / failure can tell which
/// destination is the partially-written one).
struct Root {
    source: String,
    dest: String,
    first_op: usize,
}

pub struct CopyJob {
    /// When true this is the copy half of a move: delete the sources on success.
    pub is_move: bool,

    pub total_bytes: u64,
    pub copied_bytes: u64,
    pub current_name: String,
    pub is_finished: bool,
    pub was_cancelled: bool,
    pub error: Option<String>,

    roots: Vec<Root>,
    ops: Vec<Op>,
    op_index: usize,
    input: Option<File>,
    output: Option<File>,
    // Destination + permissions of the file currently being streamed; the
    // permissions are applied only after it is fully written (see pump).
    current_dst: Option<String>,
    current_perm: u32,
}

impl CopyJob {
    pub fn new(pairs: &[(String, String)], is_move: bool) -> CopyJob {
        let mut job = CopyJob {
            is_move,
            total_bytes: 0,
            copied_bytes: 0,
            current_name: pairs
                .first()
                .map(|(_, dest)| paths::last_component(dest))
                .unwrap_or_default(),
            is_finished: false,
            was_cancelled: false,
            error: None,
            roots: Vec::new(),
            ops: Vec::new(),
            op_index: 0,
            input: None,
            output: None,
            current_dst: None,
            current_perm: 0o644,
        };
        for (source, dest) in pairs {
            job.roots.push(Root {
                source: source.clone(),
                dest: dest.clone(),
                first_op: job.ops.len(),
            });
            job.scan(source, dest);
        }
        job
    }

    /// Number of top-level entries in the job.
    pub fn root_count(&self) -> usize {
        self.roots.len()
    }

    /// Name of the destination — meaningful only when `root_count()` is 1.
    pub fn dest_name(&self) -> String {
        self.roots
            .first()
            .map(|root| paths::last_component(&root.dest))
            .unwrap_or_default()
    }

    /// Copy progress in `0…1`. Treated as complete when there is nothing to copy
    /// (e.g. only empty files or directories).
    pub fn fraction(&self) -> f64 {
        if self.total_bytes == 0 {
            return if self.is_finished { 1.0 } else { 0.0 };
        }
        (self.copied_bytes as f64 / self.total_bytes as f64).min(1.0)
    }

    // MARK: - Scanning

    fn scan(&mut self, src: &str, dst: &str) {
        // symlink_metadata does not follow symlinks, so links are detectable.
        let Ok(meta) = fs::symlink_metadata(src) else {
            return;
        };

        if meta.file_type().is_symlink() {
            if let Ok(target) = fs::read_link(src) {
                self.ops.push(Op::Symlink {
                    target: target.to_string_lossy().into_owned(),
                    dst: dst.to_string(),
                });
            }
        } else if meta.is_dir() {
            self.ops.push(Op::MakeDir {
                dst: dst.to_string(),
            });
            let mut children: Vec<String> = fs::read_dir(src)
                .map(|entries| {
                    entries
                        .flatten()
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default();
            children.sort();
            for child in children {
                self.scan(&paths::join(src, &child), &paths::join(dst, &child));
            }
        } else {
            self.ops.push(Op::CopyFile {
                src: src.to_string(),
                dst: dst.to_string(),
                perm: meta.mode() & 0o7777,
            });
            self.total_bytes += meta.len();
        }
    }

    // MARK: - Copying

    /// Perform up to roughly `max_bytes` of work, then return so the caller can
    /// refresh the UI and check for cancellation.
    pub fn pump(&mut self, max_bytes: usize) {
        if self.is_finished {
            return;
        }
        let mut budget = max_bytes;

        while budget > 0 {
            // Continue an in-progress file copy.
            if self.input.is_some() {
                let want = budget.min(CHUNK_SIZE);
                let mut buffer = vec![0u8; want];
                let read = match self.input.as_mut().unwrap().read(&mut buffer) {
                    Ok(n) => n,
                    Err(_) => {
                        self.fail("read failed");
                        return;
                    }
                };
                if read == 0 {
                    self.close_streams();
                    // The file is fully written; now stamp the source's real
                    // permissions (which may be read-only).
                    if let Some(dst) = self.current_dst.take() {
                        let _ =
                            fs::set_permissions(&dst, Permissions::from_mode(self.current_perm));
                    }
                    self.op_index += 1;
                } else {
                    if self
                        .output
                        .as_mut()
                        .map(|out| out.write_all(&buffer[..read]).is_err())
                        .unwrap_or(true)
                    {
                        self.fail("write failed");
                        return;
                    }
                    self.copied_bytes += read as u64;
                    budget -= read;
                }
                continue;
            }

            // Otherwise start the next operation.
            if self.op_index >= self.ops.len() {
                self.finish();
                return;
            }
            match &self.ops[self.op_index] {
                Op::MakeDir { dst } => {
                    let dst = dst.clone();
                    if fs::create_dir_all(&dst).is_err() {
                        self.fail(&format!("cannot create {}", paths::last_component(&dst)));
                        return;
                    }
                    self.op_index += 1;
                }
                Op::Symlink { target, dst } => {
                    let _ = std::os::unix::fs::symlink(target, dst);
                    self.op_index += 1;
                }
                Op::CopyFile { src, dst, perm } => {
                    let (src, dst, perm) = (src.clone(), dst.clone(), *perm);
                    self.current_name = paths::last_component(&dst);
                    // Create the file WRITABLE so it can be streamed into; a
                    // read-only source mode would otherwise make the destination
                    // impossible to open for writing. Real permissions are
                    // applied once the file is fully copied.
                    let output = File::create(&dst);
                    let input = File::open(&src);
                    match (input, output) {
                        (Ok(input), Ok(output)) => {
                            self.input = Some(input);
                            self.output = Some(output);
                            self.current_dst = Some(dst);
                            self.current_perm = perm;
                        }
                        _ => {
                            let name = self.current_name.clone();
                            self.fail(&format!("cannot copy {name}"));
                            return;
                        }
                    }
                    // The next loop iteration starts streaming this file's bytes.
                }
            }
        }
    }

    /// Abort the copy and remove whatever was partially written; destinations
    /// already fully copied are left in place.
    pub fn cancel(&mut self) {
        self.was_cancelled = true;
        self.close_streams();
        self.remove_current_dest();
        self.is_finished = true;
    }

    // MARK: - Helpers

    /// Finish a fully-copied job. For a move, the source trees are now removed;
    /// only a removal failure is reported (the copy itself already succeeded).
    /// Removal keeps going past a failure — reporting the first — so one
    /// stubborn entry doesn't leave every other source duplicated.
    fn finish(&mut self) {
        if self.is_move {
            for root in &self.roots {
                if let Err(e) = fs_util::remove_item(&root.source)
                    && self.error.is_none()
                {
                    self.error = Some(format!(
                        "copied, but source not removed: {}",
                        fs_util::message(&e)
                    ));
                }
            }
        }
        self.is_finished = true;
    }

    fn fail(&mut self, message: &str) {
        self.error = Some(message.to_string());
        self.close_streams();
        self.remove_current_dest();
        self.is_finished = true;
    }

    /// Remove the destination of the root the job is currently inside — the
    /// only one that may be partially written.
    fn remove_current_dest(&self) {
        let mut current: Option<&str> = None;
        for (i, root) in self.roots.iter().enumerate() {
            let end = self
                .roots
                .get(i + 1)
                .map(|next| next.first_op)
                .unwrap_or(self.ops.len());
            // A root that scanned to nothing (a vanished source) owns no ops
            // and never wrote anything — skip it.
            if root.first_op < end && root.first_op <= self.op_index {
                current = Some(&root.dest);
            }
        }
        if let Some(dest) = current {
            let _ = fs_util::remove_item(dest);
        }
    }

    fn close_streams(&mut self) {
        if let Some(mut out) = self.output.take() {
            let _ = out.flush();
        }
        self.input = None;
    }
}
