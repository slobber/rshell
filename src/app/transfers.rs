use std::path::{Path, PathBuf};

use crate::domain::{
    LogLevel, SessionTab, TransferDestination, TransferDirection, TransferStatus, TransferTask,
};

use super::{ConsoleTab, ShellCoreApp};

enum TransferRoute {
    Upload,
    Download,
    Remote {
        source_session_id: u64,
        destination_session_id: u64,
    },
}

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
        let mut queued = 0;
        for name in names {
            if self.queue_one_transfer(tab, direction, name) {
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
        let mut queued = 0;
        for file in &tree.files {
            let id = self.next_transfer_id;
            self.next_transfer_id += 1;
            let source = file.local.display().to_string();
            let task = TransferTask {
                id,
                tab_id: tab.id,
                name: file.name.clone(),
                direction: TransferDirection::Upload,
                destination_side,
                source: source.clone(),
                destination: file.remote.clone(),
                total_bytes: file.size.max(1) as f64,
                transferred_bytes: 0.0,
                speed_bps: 0.0,
                status: TransferStatus::Active,
                logged_done: false,
            };
            self.transfers.push(task);
            if self.ssh.upload(
                destination_session_id,
                id,
                source,
                file.remote.clone(),
                file.size,
                self.settings.transfer_conflict,
            ) {
                queued += 1;
                self.log(
                    LogLevel::Transfer,
                    format!(
                        "[SFTP Upload] queued {} ({})",
                        file.name,
                        crate::domain::format_bytes(file.size)
                    ),
                );
            } else if let Some(task) = self.transfers.iter_mut().find(|task| task.id == id) {
                task.status = TransferStatus::Failed;
            }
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
        self.toast(self.t("transfer_queued"));
    }

    fn queue_one_transfer(
        &mut self,
        tab: &SessionTab,
        direction: TransferDirection,
        selected_name: &str,
    ) -> bool {
        let left_remote = tab.left_host_id.is_some();
        let left_session_id = tab.left_session_id;
        let destination_side = match direction {
            TransferDirection::Upload => TransferDestination::RightRemote,
            TransferDirection::Download if left_remote => TransferDestination::LeftRemote,
            TransferDirection::Download => TransferDestination::Local,
            TransferDirection::RemoteToRemote => return false,
        };
        let (entry, source, destination, size, task_direction, route) = match direction {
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
                    if let Some(source_session_id) = left_session_id {
                        TransferRoute::Remote {
                            source_session_id,
                            destination_session_id: tab.id,
                        }
                    } else {
                        TransferRoute::Upload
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
                    if let Some(destination_session_id) = left_session_id {
                        TransferRoute::Remote {
                            source_session_id: tab.id,
                            destination_session_id,
                        }
                    } else {
                        TransferRoute::Download
                    },
                )
            }
            TransferDirection::RemoteToRemote => return false,
        };
        let id = self.next_transfer_id;
        self.next_transfer_id += 1;
        let task = TransferTask {
            id,
            tab_id: tab.id,
            name: entry.name.clone(),
            direction: task_direction,
            destination_side,
            source: source.clone(),
            destination: destination.clone(),
            total_bytes: size.max(1) as f64,
            transferred_bytes: 0.0,
            speed_bps: 0.0,
            status: TransferStatus::Active,
            logged_done: false,
        };
        self.transfers.push(task);
        let conflict = self.settings.transfer_conflict;
        let accepted = match route {
            TransferRoute::Upload => {
                self.ssh.upload(tab.id, id, source, destination, size, conflict)
            }
            TransferRoute::Download => {
                self.ssh
                    .download(tab.id, id, source, destination, size, conflict)
            }
            TransferRoute::Remote {
                source_session_id,
                destination_session_id,
            } => self.ssh.copy_remote_to_remote(
                id,
                source_session_id,
                source,
                destination_session_id,
                destination,
                size,
                conflict,
            ),
        };
        if !accepted {
            if let Some(task) = self.transfers.iter_mut().find(|task| task.id == id) {
                task.status = TransferStatus::Failed;
            }
            self.log(
                LogLevel::Error,
                format!("SFTP channel is unavailable for {}", entry.name),
            );
            return false;
        }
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
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            tree.directories.push(remote.clone());
            collect_directory_tree(path, &remote, &mut tree);
        } else if file_type.is_file() {
            tree.files.push(UploadFile {
                local: path.clone(),
                remote,
                name: name.to_owned(),
                size: metadata.len(),
            });
        }
    }
    tree
}

fn collect_directory_tree(directory: &Path, remote_dir: &str, tree: &mut UploadTree) {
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
        if file_type.is_dir() {
            tree.directories.push(remote.clone());
            collect_directory_tree(&path, &remote, tree);
        } else if file_type.is_file() {
            let size = entry.metadata().map(|metadata| metadata.len()).unwrap_or(0);
            tree.files.push(UploadFile {
                local: path,
                remote,
                name,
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

    use super::collect_upload_tree;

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

        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn upload_tree_keeps_top_level_files() {
        let base = scratch_dir();
        let file = base.join("a.txt");
        std::fs::write(&file, b"hello").unwrap();

        let tree = collect_upload_tree(&[file], "/remote/");
        assert!(tree.directories.is_empty());
        assert_eq!(tree.files.len(), 1);
        assert_eq!(tree.files[0].remote, "/remote/a.txt");
        assert_eq!(tree.files[0].size, 5);

        std::fs::remove_dir_all(&base).unwrap();
    }
}
