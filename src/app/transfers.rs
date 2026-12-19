use std::path::{Path, PathBuf};

use crate::domain::{
    LogLevel, SessionTab, TransferDestination, TransferDirection, TransferRoute, TransferStatus,
    TransferTask,
};

use super::{ConsoleTab, ShellCoreApp};

impl ShellCoreApp {
    pub fn queue_transfer(&mut self, tab_id: u64, direction: TransferDirection) {
        let Some(tab) = self.workspace.find_tab(tab_id).cloned() else {
            return;
        };
        self.queue_transfer_for_tab(&tab, direction);
    }

    pub fn queue_transfer_for_tab(&mut self, tab: &SessionTab, direction: TransferDirection) {
        let names = match direction {
            TransferDirection::Upload => tab.local_selected.clone(),
            TransferDirection::Download => tab.remote_selected.clone(),
            TransferDirection::RemoteToRemote => return,
        };
        self.queue_transfers_for_tab(tab, direction, &names);
    }

    pub fn queue_transfers_for_tab(
        &mut self,
        tab: &SessionTab,
        direction: TransferDirection,
        names: &[String],
    ) {
        if matches!(direction, TransferDirection::RemoteToRemote) {
            return;
        }
        if names.is_empty() {
            self.toast(self.t("select_file_first"));
            return;
        }
        if direction == TransferDirection::Upload && tab.left_host_id.is_none() {
            let has_directory = names.iter().any(|name| {
                tab.local_entries
                    .iter()
                    .any(|entry| entry.name == *name && entry.is_dir)
            });
            if has_directory {
                let paths = names
                    .iter()
                    .map(|name| {
                        crate::local_fs::resolve(&crate::local_fs::join(&tab.local_cwd, name))
                    })
                    .collect::<Vec<_>>();
                self.queue_upload_paths(
                    tab,
                    tab.id,
                    &tab.remote_cwd,
                    TransferDestination::RightRemote,
                    &paths,
                );
                return;
            }
        }
        let left_remote = tab.left_host_id.is_some();
        if left_remote && tab.left_session_id.is_none() {
            self.toast("SFTP source channel is not available");
            return;
        }

        let transfers_before = self.transfers.len();
        let group_id = self.next_transfer_group_id;
        self.next_transfer_group_id += 1;
        let group_name = match direction {
            TransferDirection::Upload => tab.local_cwd.clone(),
            TransferDirection::Download => tab.remote_cwd.clone(),
            TransferDirection::RemoteToRemote => return,
        };
        let mut queued = 0;
        for name in names {
            if self.queue_one_transfer(tab, direction, name, group_id, &group_name) {
                queued += 1;
            }
        }
        if queued == 0 {
            if self.transfers.len() > transfers_before {
                self.toast(self.t("sftp_channel_unavailable"));
            } else {
                self.toast(self.t("select_file_first"));
            }
            return;
        }
        self.console_tab = ConsoleTab::Transfers;
        self.settings.console_collapsed = false;
        self.pump_transfer_queue();
        self.toast(self.t("transfer_queued"));
    }

    pub fn queue_upload_paths(
        &mut self,
        tab: &SessionTab,
        destination_session_id: u64,
        destination_dir: &str,
        destination_side: TransferDestination,
        paths: &[std::path::PathBuf],
    ) {
        let tree = collect_upload_tree(paths, destination_dir);
        let mut created = 0;
        for directory in &tree.directories {
            if self
                .ssh
                .ensure_remote_directory(destination_session_id, directory.clone())
            {
                created += 1;
            }
        }
        let mut group_ids = std::collections::HashMap::new();
        let mut queued = 0;
        for file in &tree.files {
            let id = self.next_transfer_id;
            self.next_transfer_id += 1;
            let group_id = *group_ids.entry(file.group.clone()).or_insert_with(|| {
                let id = self.next_transfer_group_id;
                self.next_transfer_group_id += 1;
                id
            });
            let source = file.local.display().to_string();
            let task = TransferTask {
                id,
                tab_id: tab.id,
                name: file.name.clone(),
                direction: TransferDirection::Upload,
                destination_side,
                source: source.clone(),
                destination: file.remote.clone(),
                route: TransferRoute::Upload {
                    destination_session_id,
                },
                group_id,
                group_name: file.group.clone(),
                relative_path: file.relative_path.clone(),
                worker_started: false,
                resume_requested: false,
                total_bytes: file.size.max(1) as f64,
                transferred_bytes: 0.0,
                speed_bps: 0.0,
                status: TransferStatus::Queued,
                logged_done: false,
            };
            self.transfers.push(task);
            queued += 1;
            self.log(
                LogLevel::Transfer,
                format!(
                    "[SFTP Upload] queued {} ({})",
                    file.name,
                    crate::domain::format_bytes(file.size)
                ),
            );
        }
        if queued == 0 && created == 0 {
            self.toast(self.t("sftp_channel_unavailable"));
            return;
        }
        if queued == 0 {
            self.toast(self.t("folders_created"));
            return;
        }
        self.console_tab = ConsoleTab::Transfers;
        self.settings.console_collapsed = false;
        self.pump_transfer_queue();
        self.toast(self.t("transfer_queued"));
    }

    fn queue_one_transfer(
        &mut self,
        tab: &SessionTab,
        direction: TransferDirection,
        selected_name: &str,
        group_id: u64,
        group_name: &str,
    ) -> bool {
        let left_remote = tab.left_host_id.is_some();
        let left_session_id = tab.left_session_id;
        let destination_side = match direction {
            TransferDirection::Upload => TransferDestination::RightRemote,
            TransferDirection::Download if left_remote => TransferDestination::LeftRemote,
            TransferDirection::Download => TransferDestination::Local,
            TransferDirection::RemoteToRemote => return false,
        };
        let (entry, source, destination, size, task_direction) = match direction {
            TransferDirection::Upload => {
                let Some(entry) = tab
                    .local_entries
                    .iter()
                    .find(|entry| entry.name == selected_name && !entry.is_dir)
                else {
                    return false;
                };
                (
                    entry.clone(),
                    if left_remote {
                        join_remote(&tab.local_cwd, &entry.name)
                    } else {
                        crate::local_fs::join(&tab.local_cwd, &entry.name)
                    },
                    join_remote(&tab.remote_cwd, &entry.name),
                    entry.size,
                    if left_remote {
                        TransferDirection::RemoteToRemote
                    } else {
                        TransferDirection::Upload
                    },
                )
            }
            TransferDirection::Download => {
                let Some(entry) = tab
                    .remote_entries
                    .iter()
                    .find(|entry| entry.name == selected_name && !entry.is_dir)
                else {
                    return false;
                };
                (
                    entry.clone(),
                    join_remote(&tab.remote_cwd, &entry.name),
                    if left_remote {
                        join_remote(&tab.local_cwd, &entry.name)
                    } else {
                        crate::local_fs::join(&tab.local_cwd, &entry.name)
                    },
                    entry.size,
                    if left_remote {
                        TransferDirection::RemoteToRemote
                    } else {
                        TransferDirection::Download
                    },
                )
            }
            TransferDirection::RemoteToRemote => return false,
        };
        let id = self.next_transfer_id;
        self.next_transfer_id += 1;
        let route = match task_direction {
            TransferDirection::Upload => TransferRoute::Upload {
                destination_session_id: tab.id,
            },
            TransferDirection::Download => TransferRoute::Download {
                source_session_id: tab.id,
            },
            TransferDirection::RemoteToRemote if direction == TransferDirection::Upload => {
                let Some(source_session_id) = left_session_id else {
                    return false;
                };
                TransferRoute::Remote {
                    source_session_id,
                    destination_session_id: tab.id,
                }
            }
            TransferDirection::RemoteToRemote => {
                let Some(destination_session_id) = left_session_id else {
                    return false;
                };
                TransferRoute::Remote {
                    source_session_id: tab.id,
                    destination_session_id,
                }
            }
        };
        let task = TransferTask {
            id,
            tab_id: tab.id,
            name: entry.name.clone(),
            direction: task_direction,
            destination_side,
            source: source.clone(),
            destination: destination.clone(),
            route,
            group_id,
            group_name: group_name.to_owned(),
            relative_path: entry.name.clone(),
            worker_started: false,
            resume_requested: false,
            total_bytes: size.max(1) as f64,
            transferred_bytes: 0.0,
            speed_bps: 0.0,
            status: TransferStatus::Queued,
            logged_done: false,
        };
        self.transfers.push(task);
        self.log(
            LogLevel::Transfer,
            format!(
                "[SFTP {}] queued {} ({})",
                match task_direction {
                    TransferDirection::Upload => "Upload",
                    TransferDirection::Download => "Download",
                    TransferDirection::RemoteToRemote => "Remote",
                },
                entry.name,
                crate::domain::format_bytes(size)
            ),
        );
        true
    }

    pub(super) fn pump_transfer_queue(&mut self) {
        let limit = self.settings.transfer_concurrency.clamp(1, 5);
        for id in launchable_transfer_ids(&self.transfers, limit) {
            let Some(task) = self.transfers.iter_mut().find(|task| task.id == id) else {
                continue;
            };
            task.status = TransferStatus::Active;
            task.worker_started = true;
            let task = task.clone();
            let accepted = match task.route {
                TransferRoute::Upload {
                    destination_session_id,
                } => self.ssh.upload(
                    destination_session_id,
                    task.id,
                    task.source,
                    task.destination,
                    task.total_bytes as u64,
                    self.settings.transfer_conflict,
                    task.resume_requested,
                ),
                TransferRoute::Download { source_session_id } => self.ssh.download(
                    source_session_id,
                    task.id,
                    task.source,
                    task.destination,
                    task.total_bytes as u64,
                    self.settings.transfer_conflict,
                    task.resume_requested,
                ),
                TransferRoute::Remote {
                    source_session_id,
                    destination_session_id,
                } => {
                    self.ssh.copy_remote_to_remote(
                        task.id,
                        source_session_id,
                        task.source,
                        destination_session_id,
                        task.destination,
                        task.total_bytes as u64,
                        self.settings.transfer_conflict,
                        task.resume_requested,
                    )
                }
            };
            if !accepted {
                if let Some(task) = self.transfers.iter_mut().find(|task| task.id == id) {
                    task.status = TransferStatus::Failed;
                    task.speed_bps = 0.0;
                }
                self.log(
                    LogLevel::Error,
                    format!("SFTP channel is unavailable for {}", task.name),
                );
            }
        }
    }

    pub(crate) fn pause_transfer(&mut self, id: u64) {
        let Some(task) = self.transfers.iter_mut().find(|task| task.id == id) else {
            return;
        };
        if task.worker_started && task.status == TransferStatus::Active {
            if self.ssh.pause_transfer(id) {
                task.status = TransferStatus::Paused;
            }
        } else if task.status == TransferStatus::Queued {
            task.status = TransferStatus::Paused;
        }
    }

    pub(crate) fn resume_transfer(&mut self, id: u64) {
        let Some(task) = self.transfers.iter_mut().find(|task| task.id == id) else {
            return;
        };
        match task.status {
            TransferStatus::Failed => {
                prepare_failed_transfer_for_resume(task);
            }
            TransferStatus::Paused if task.worker_started => {
                if self.ssh.resume_transfer(id) {
                    task.status = TransferStatus::Active;
                } else {
                    return;
                }
            }
            TransferStatus::Paused => {
                task.status = TransferStatus::Queued;
            }
            _ => return,
        }
        self.pump_transfer_queue();
    }

    pub(crate) fn pause_transfer_group(&mut self, group_id: u64) {
        self.pause_transfer_folder_scope(group_id, None);
    }

    pub(crate) fn pause_transfer_folder(&mut self, group_id: u64, folder: &str) {
        self.pause_transfer_folder_scope(group_id, Some(folder));
    }

    fn pause_transfer_folder_scope(&mut self, group_id: u64, folder: Option<&str>) {
        for id in self.transfer_ids_in_folder(group_id, folder) {
            self.pause_transfer(id);
        }
    }

    pub(crate) fn resume_transfer_group(&mut self, group_id: u64) {
        self.resume_transfer_folder_scope(group_id, None);
    }

    pub(crate) fn resume_transfer_folder(&mut self, group_id: u64, folder: &str) {
        self.resume_transfer_folder_scope(group_id, Some(folder));
    }

    fn resume_transfer_folder_scope(&mut self, group_id: u64, folder: Option<&str>) {
        let ids = self
            .transfer_ids_in_folder(group_id, folder)
            .into_iter()
            .filter(|id| {
                self.transfers
                    .iter()
                    .find(|task| task.id == *id)
                    .is_some_and(|task| {
                        matches!(task.status, TransferStatus::Paused | TransferStatus::Failed)
                    })
            })
            .collect::<Vec<_>>();
        for id in ids {
            self.resume_transfer(id);
        }
    }

    pub(crate) fn remove_transfer(&mut self, id: u64) {
        let Some(task) = self.transfers.iter().find(|task| task.id == id).cloned() else {
            return;
        };
        if task.worker_started
            && matches!(task.status, TransferStatus::Active | TransferStatus::Paused)
        {
            self.ssh.cancel_transfer(id);
        }
        self.transfers.retain(|task| task.id != id);
    }

    pub(crate) fn remove_transfer_group(&mut self, group_id: u64) {
        self.remove_transfer_folder_scope(group_id, None);
    }

    pub(crate) fn remove_transfer_folder(&mut self, group_id: u64, folder: &str) {
        self.remove_transfer_folder_scope(group_id, Some(folder));
    }

    fn remove_transfer_folder_scope(&mut self, group_id: u64, folder: Option<&str>) {
        for id in self.transfer_ids_in_folder(group_id, folder) {
            self.remove_transfer(id);
        }
        self.pump_transfer_queue();
    }

    pub(crate) fn promote_transfer(&mut self, id: u64) {
        if !promote_transfer_in(&mut self.transfers, id) {
            return;
        }
        self.pump_transfer_queue();
    }

    pub(crate) fn promote_transfer_group(&mut self, group_id: u64) {
        self.promote_transfer_folder_scope(group_id, None);
    }

    pub(crate) fn promote_transfer_folder(&mut self, group_id: u64, folder: &str) {
        self.promote_transfer_folder_scope(group_id, Some(folder));
    }

    fn promote_transfer_folder_scope(&mut self, group_id: u64, folder: Option<&str>) {
        let mut promoted = Vec::new();
        let mut remaining = Vec::with_capacity(self.transfers.len());
        for task in self.transfers.drain(..) {
            if task_is_in_folder(&task, group_id, folder) {
                promoted.push(task);
            } else {
                remaining.push(task);
            }
        }
        promoted.extend(remaining);
        self.transfers = promoted;
        self.pump_transfer_queue();
    }

    fn transfer_ids_in_folder(&self, group_id: u64, folder: Option<&str>) -> Vec<u64> {
        self.transfers
            .iter()
            .filter(|task| task_is_in_folder(task, group_id, folder))
            .map(|task| task.id)
            .collect()
    }
}

fn task_is_in_folder(task: &TransferTask, group_id: u64, folder: Option<&str>) -> bool {
    task.group_id == group_id
        && folder.is_none_or(|folder| {
            task.relative_path == folder
                || task
                    .relative_path
                    .strip_prefix(folder)
                    .is_some_and(|suffix| suffix.starts_with('/'))
        })
}

fn promote_transfer_in(tasks: &mut Vec<TransferTask>, id: u64) -> bool {
    let Some(position) = tasks.iter().position(|task| task.id == id) else {
        return false;
    };
    let task = tasks.remove(position);
    tasks.insert(0, task);
    true
}

fn launchable_transfer_ids(tasks: &[TransferTask], limit: usize) -> Vec<u64> {
    let limit = limit.clamp(1, 5);
    let active = tasks
        .iter()
        .filter(|task| {
            task.status == TransferStatus::Active
                || (task.status == TransferStatus::Paused && task.worker_started)
        })
        .count();
    tasks
        .iter()
        .filter(|task| task.status == TransferStatus::Queued)
        .take(limit.saturating_sub(active))
        .map(|task| task.id)
        .collect()
}

fn prepare_failed_transfer_for_resume(task: &mut TransferTask) {
    task.status = TransferStatus::Queued;
    task.worker_started = false;
    task.resume_requested = task.transferred_bytes > 0.0;
    task.speed_bps = 0.0;
}

#[derive(Default)]
struct UploadTree {
    directories: Vec<String>,
    files: Vec<UploadFile>,
}

struct UploadFile {
    local: PathBuf,
    remote: String,
    name: String,
    group: String,
    relative_path: String,
    size: u64,
}

fn collect_upload_tree(paths: &[PathBuf], destination_dir: &str) -> UploadTree {
    let mut tree = UploadTree::default();
    for path in paths {
        let Ok(metadata) = std::fs::symlink_metadata(path) else {
            continue;
        };
        let file_type = metadata.file_type();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let remote = join_remote(destination_dir, name);
        let absolute_path = std::path::absolute(path).unwrap_or_else(|_| path.clone());
        let source_path = crate::local_fs::display_path(&absolute_path);
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            tree.directories.push(remote.clone());
            collect_directory_tree(path, &remote, "", &source_path, &mut tree);
        } else if file_type.is_file() {
            let source_parent = path
                .parent()
                .map(|parent| {
                    std::path::absolute(parent)
                        .map(|parent| crate::local_fs::display_path(&parent))
                        .unwrap_or_else(|_| parent.display().to_string())
                })
                .unwrap_or_else(|| destination_dir.to_owned());
            tree.files.push(UploadFile {
                local: path.clone(),
                remote,
                name: name.to_owned(),
                group: source_parent,
                relative_path: name.to_owned(),
                size: metadata.len(),
            });
        }
    }
    tree
}

fn collect_directory_tree(
    directory: &Path,
    remote_dir: &str,
    relative_dir: &str,
    group: &str,
    tree: &mut UploadTree,
) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        let Some(name) = path
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned)
        else {
            continue;
        };
        let remote = join_remote(remote_dir, &name);
        let relative_path = if relative_dir.is_empty() {
            name.clone()
        } else {
            format!("{relative_dir}/{name}")
        };
        if file_type.is_dir() {
            tree.directories.push(remote.clone());
            collect_directory_tree(&path, &remote, &relative_path, group, tree);
        } else if file_type.is_file() {
            let size = entry.metadata().map(|metadata| metadata.len()).unwrap_or(0);
            tree.files.push(UploadFile {
                local: path,
                remote,
                name,
                group: group.to_owned(),
                relative_path,
                size,
            });
        }
    }
}

fn join_remote(parent: &str, name: &str) -> String {
    if parent.ends_with('/') {
        format!("{parent}{name}")
    } else {
        format!("{parent}/{name}")
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{
        collect_upload_tree, launchable_transfer_ids, prepare_failed_transfer_for_resume,
        promote_transfer_in, task_is_in_folder,
    };
    use crate::domain::{
        TransferDestination, TransferDirection, TransferRoute, TransferStatus, TransferTask,
    };

    fn scratch_dir() -> PathBuf {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default();
        let directory =
            std::env::temp_dir().join(format!("rshell-upload-{}-{unique}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        directory
    }

    #[test]
    fn upload_tree_walks_nested_directories_in_order() {
        let base = scratch_dir();
        std::fs::create_dir_all(base.join("sub")).unwrap();
        std::fs::write(base.join("a.txt"), b"hello").unwrap();
        std::fs::write(base.join("sub/b.txt"), b"world!").unwrap();

        let tree = collect_upload_tree(std::slice::from_ref(&base), "/remote");
        let root = format!("/remote/{}", base.file_name().unwrap().to_str().unwrap());
        assert_eq!(tree.directories, vec![root.clone(), format!("{root}/sub")]);
        let paths = tree
            .files
            .iter()
            .map(|file| file.remote.clone())
            .collect::<Vec<_>>();
        assert_eq!(paths.len(), 2);
        assert!(paths.contains(&format!("{root}/a.txt")));
        assert!(paths.contains(&format!("{root}/sub/b.txt")));
        let source_group = std::path::absolute(&base).unwrap();
        let source_group = crate::local_fs::display_path(&source_group);
        assert!(tree
            .files
            .iter()
            .all(|file| file.group == source_group));
        assert!(tree
            .files
            .iter()
            .any(|file| file.relative_path == "sub/b.txt"));

        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn upload_tree_keeps_top_level_files() {
        let base = scratch_dir();
        let file = base.join("a.txt");
        std::fs::write(&file, b"hello").unwrap();

        let tree = collect_upload_tree(std::slice::from_ref(&file), "/remote/");
        assert!(tree.directories.is_empty());
        assert_eq!(tree.files.len(), 1);
        assert_eq!(tree.files[0].remote, "/remote/a.txt");
        assert_eq!(tree.files[0].size, 5);
        assert_eq!(tree.files[0].group, crate::local_fs::display_path(&base));

        std::fs::remove_dir_all(&base).unwrap();
    }

    fn transfer(id: u64, status: TransferStatus) -> TransferTask {
        TransferTask {
            id,
            tab_id: 1,
            name: format!("file-{id}"),
            direction: TransferDirection::Upload,
            destination_side: TransferDestination::RightRemote,
            source: String::new(),
            destination: String::new(),
            route: TransferRoute::Upload {
                destination_session_id: 1,
            },
            group_id: 1,
            group_name: "folder".to_owned(),
            relative_path: format!("file-{id}"),
            worker_started: status == TransferStatus::Active,
            resume_requested: false,
            total_bytes: 1.0,
            transferred_bytes: 0.0,
            speed_bps: 0.0,
            status,
            logged_done: false,
        }
    }

    #[test]
    fn transfer_launcher_respects_active_slots_and_fifo_order() {
        let tasks = vec![
            transfer(1, TransferStatus::Active),
            transfer(2, TransferStatus::Queued),
            transfer(3, TransferStatus::Queued),
            transfer(4, TransferStatus::Queued),
        ];

        assert_eq!(launchable_transfer_ids(&tasks, 3), vec![2, 3]);
        assert!(launchable_transfer_ids(&tasks, 1).is_empty());
    }

    #[test]
    fn paused_started_transfers_keep_their_concurrency_slot() {
        let mut paused = transfer(2, TransferStatus::Paused);
        paused.worker_started = true;
        let tasks = vec![
            transfer(1, TransferStatus::Active),
            paused,
            transfer(3, TransferStatus::Queued),
            transfer(4, TransferStatus::Queued),
        ];

        assert_eq!(launchable_transfer_ids(&tasks, 3), vec![3]);
    }

    #[test]
    fn nested_folder_scope_matches_only_its_own_children() {
        let mut nested = transfer(1, TransferStatus::Queued);
        nested.relative_path = "src/nested/a.txt".to_owned();
        let mut sibling = transfer(2, TransferStatus::Queued);
        sibling.relative_path = "src-archive/b.txt".to_owned();

        assert!(task_is_in_folder(&nested, 1, Some("src/nested")));
        assert!(!task_is_in_folder(&sibling, 1, Some("src/nested")));
        assert!(task_is_in_folder(&sibling, 1, None));
        assert!(!task_is_in_folder(&sibling, 2, None));
    }

    #[test]
    fn promoted_file_moves_ahead_of_every_queued_file() {
        let mut tasks = vec![
            transfer(1, TransferStatus::Active),
            transfer(2, TransferStatus::Queued),
            transfer(3, TransferStatus::Queued),
            transfer(4, TransferStatus::Queued),
        ];

        assert!(promote_transfer_in(&mut tasks, 4));
        assert_eq!(
            tasks.iter().map(|task| task.id).collect::<Vec<_>>(),
            vec![4, 1, 2, 3]
        );
        assert_eq!(launchable_transfer_ids(&tasks, 3), vec![4, 2]);
    }

    #[test]
    fn failed_transfer_with_partial_progress_requests_resume() {
        let mut partial = transfer(1, TransferStatus::Failed);
        partial.transferred_bytes = 512.0;
        prepare_failed_transfer_for_resume(&mut partial);
        assert_eq!(partial.status, TransferStatus::Queued);
        assert!(partial.resume_requested);
        assert!(!partial.worker_started);

        let mut untouched = transfer(2, TransferStatus::Failed);
        prepare_failed_transfer_for_resume(&mut untouched);
        assert_eq!(untouched.status, TransferStatus::Queued);
        assert!(!untouched.resume_requested);
    }
}
