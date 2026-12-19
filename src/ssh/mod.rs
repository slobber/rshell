use std::collections::HashMap;
use std::future::Future;
use std::io::{Read, SeekFrom, Write};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize};
use russh::client;
use russh::keys::ssh_key::HashAlg;
use russh::keys::{PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh::{ChannelMsg, ChannelWriteHalf, Disconnect};
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::{FileAttributes, OpenFlags};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::mpsc as tokio_mpsc;

use crate::domain::{BastionKind, FileEntry, Host, HostOs, LogLevel, TransferConflict};
use crate::local_fs;

pub mod bastion;

use bastion::{BastionContext, BastionDriver, BastionPhase, DriverAction, ScreenView};

#[derive(Clone, Debug)]
pub enum SshAuthMaterial {
    Password(String),
    PrivateKey(String),
    Agent,
}

#[derive(Clone, Debug)]
pub struct JumpConnection {
    pub host: Host,
    pub auth: SshAuthMaterial,
}

#[derive(Clone, Debug)]
pub struct SessionPlan {
    /// Host shown in the tree; also the id used by tabs and events.
    pub target: Host,
    /// Endpoint that actually carries the SSH connection.
    pub transport: Host,
    pub bastion: Option<BastionContext>,
}

#[derive(Clone, Debug, Default)]
pub struct FileHashes {
    pub md5: String,
    pub sha1: String,
    pub sha256: String,
    pub sha512: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SshMode {
    Terminal { cols: u32, rows: u32 },
    Sftp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TunnelMode {
    Local,
    Remote,
    Dynamic,
}

#[derive(Debug)]
pub enum SshEvent {
    Connected {
        tab_id: u64,
        host_id: u64,
        latency_ms: u32,
    },
    ConnectFailed {
        tab_id: u64,
        host_id: u64,
        message: String,
    },
    Latency {
        host_id: u64,
        latency_ms: u32,
    },
    OsDetected {
        host_id: u64,
        os: HostOs,
    },
    SessionReady {
        tab_id: u64,
        host_id: u64,
    },
    BastionState {
        tab_id: u64,
        phase: BastionPhase,
        reason: Option<String>,
        paused: bool,
    },
    HostKey {
        tab_id: u64,
        host_key: String,
        fingerprint: String,
        trusted: bool,
        mismatch: bool,
    },
    TerminalData {
        tab_id: u64,
        data: Vec<u8>,
    },
    TerminalClosed {
        tab_id: u64,
        host_id: u64,
        message: String,
    },
    TunnelStarted {
        tunnel_id: u64,
        local: String,
    },
    TunnelFailed {
        tunnel_id: u64,
        message: String,
    },
    TunnelStopped {
        tunnel_id: u64,
    },
    SftpHome {
        tab_id: u64,
        path: String,
    },
    RemoteEntries {
        tab_id: u64,
        path: String,
        entries: Vec<FileEntry>,
    },
    RemoteError {
        tab_id: u64,
        path: String,
        message: String,
    },
    FileContent {
        tab_id: u64,
        path: String,
        content: String,
        truncated: bool,
    },
    FileSaved {
        tab_id: u64,
        path: String,
    },
    PermissionsChanged {
        tab_id: u64,
        path: String,
        mode: String,
    },
    HashResult {
        tab_id: u64,
        path: String,
        hashes: FileHashes,
    },
    SftpChanged {
        tab_id: u64,
        directory: String,
        message: String,
    },
    TransferProgress {
        transfer_id: u64,
        transferred_bytes: f64,
        total_bytes: f64,
        speed_bps: f64,
    },
    TransferDone {
        transfer_id: u64,
        total_bytes: f64,
    },
    TransferFailed {
        transfer_id: u64,
        message: String,
    },
    TransferSkipped {
        transfer_id: u64,
        message: String,
    },
    TransferRenamed {
        transfer_id: u64,
        destination: String,
    },
    TransferCancelled {
        transfer_id: u64,
    },
    ClipboardFilesReady {
        request_id: u64,
        paths: Vec<PathBuf>,
    },
    ClipboardFilesFailed {
        request_id: u64,
        message: String,
    },
    Notice {
        tab_id: u64,
        level: LogLevel,
        message: String,
    },
}

enum SshCommand {
    Input(Vec<u8>),
    Resize {
        cols: u32,
        rows: u32,
    },
    ListRemote(String),
    ReadRemoteFile(String),
    SaveRemoteFile {
        path: String,
        content: String,
    },
    Upload {
        transfer_id: u64,
        local_path: String,
        remote_path: String,
        total_bytes: u64,
        conflict: TransferConflict,
        resume: bool,
        control: Arc<TransferControl>,
    },
    Download {
        transfer_id: u64,
        remote_path: String,
        local_path: String,
        total_bytes: u64,
        conflict: TransferConflict,
        resume: bool,
        control: Arc<TransferControl>,
    },
    SetPermissions {
        path: String,
        mode: String,
    },
    CreateDirectory(String),
    EnsureDirectory(String),
    StartTunnel {
        tunnel_id: u64,
        mode: TunnelMode,
        bind_address: String,
        bind_port: u16,
        target_host: String,
        target_port: u16,
    },
    StopTunnel {
        tunnel_id: u64,
    },
    BastionResume,
    BastionCancel,
    RenameEntry {
        old_path: String,
        new_path: String,
    },
    RemoveEntry {
        path: String,
        is_dir: bool,
    },
    HashRemote(String),
    Disconnect,
}

struct SessionEntry {
    host_id: u64,
    tx: tokio_mpsc::UnboundedSender<SshCommand>,
}

pub struct SshManager {
    sessions: HashMap<u64, SessionEntry>,
    sftp_sessions: Arc<Mutex<HashMap<u64, Arc<SftpSession>>>>,
    events: Receiver<SshEvent>,
    event_tx: Sender<SshEvent>,
    transfer_controls: Arc<Mutex<HashMap<u64, Arc<TransferControl>>>>,
    known_hosts: HashMap<String, String>,
}

const TRANSFER_CANCELLED: &str = "rshell-transfer-cancelled";
const TRANSFER_RUNNING: u8 = 0;
const TRANSFER_PAUSED: u8 = 1;
const TRANSFER_CANCELLED_STATE: u8 = 2;

struct TransferControl {
    state: AtomicU8,
}

impl TransferControl {
    fn new() -> Self {
        Self {
            state: AtomicU8::new(TRANSFER_RUNNING),
        }
    }

    fn pause(&self) -> bool {
        match self.state.compare_exchange(
            TRANSFER_RUNNING,
            TRANSFER_PAUSED,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => true,
            Err(state) => state == TRANSFER_PAUSED,
        }
    }

    fn resume(&self) -> bool {
        match self.state.compare_exchange(
            TRANSFER_PAUSED,
            TRANSFER_RUNNING,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => true,
            Err(state) => state == TRANSFER_RUNNING,
        }
    }

    fn cancel(&self) {
        self.state
            .store(TRANSFER_CANCELLED_STATE, Ordering::Release);
    }

    async fn wait_until_runnable(&self) -> Result<(), String> {
        loop {
            match self.state.load(Ordering::Acquire) {
                TRANSFER_RUNNING => return Ok(()),
                TRANSFER_CANCELLED_STATE => return Err(TRANSFER_CANCELLED.to_owned()),
                _ => tokio::time::sleep(Duration::from_millis(40)).await,
            }
        }
    }
}

impl SshManager {
    pub fn new(known_hosts: HashMap<String, String>) -> Self {
        let (event_tx, events) = mpsc::channel();
        Self {
            sessions: HashMap::new(),
            sftp_sessions: Arc::new(Mutex::new(HashMap::new())),
            events,
            event_tx,
            transfer_controls: Arc::new(Mutex::new(HashMap::new())),
            known_hosts,
        }
    }

    pub fn known_hosts(&self) -> &HashMap<String, String> {
        &self.known_hosts
    }

    pub fn trust_host_key(&mut self, host_key: String, fingerprint: String) {
        self.known_hosts.insert(host_key, fingerprint);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn open_terminal(
        &mut self,
        tab_id: u64,
        plan: SessionPlan,
        auth: SshAuthMaterial,
        jump: Option<JumpConnection>,
        cols: u32,
        rows: u32,
    ) -> Result<(), String> {
        self.start_session(
            tab_id,
            plan,
            auth,
            jump,
            SshMode::Terminal {
                cols: cols.max(20),
                rows: rows.max(8),
            },
        )
    }

    pub fn open_sftp(
        &mut self,
        tab_id: u64,
        host: Host,
        auth: SshAuthMaterial,
        jump: Option<JumpConnection>,
    ) -> Result<(), String> {
        let plan = SessionPlan {
            target: host.clone(),
            transport: host,
            bastion: None,
        };
        self.start_session(tab_id, plan, auth, jump, SshMode::Sftp)
    }

    pub fn resume_bastion(&self, tab_id: u64) -> bool {
        self.send(tab_id, SshCommand::BastionResume)
    }

    pub fn cancel_bastion(&self, tab_id: u64) -> bool {
        self.send(tab_id, SshCommand::BastionCancel)
    }

    pub fn open_local_terminal(
        &mut self,
        tab_id: u64,
        host: Host,
        cols: u32,
        rows: u32,
    ) -> Result<(), String> {
        let host_id = host.id;
        let event_tx = self.event_tx.clone();
        let (command_tx, command_rx) = tokio_mpsc::unbounded_channel();
        let thread_name = format!("rshell-wsl-{tab_id}");
        std::thread::Builder::new()
            .name(thread_name)
            .spawn(move || run_local_shell(tab_id, host, cols, rows, command_rx, event_tx))
            .map_err(|error| format!("Could not start WSL worker: {error}"))?;

        self.sessions.insert(
            tab_id,
            SessionEntry {
                host_id,
                tx: command_tx,
            },
        );
        Ok(())
    }

    fn start_session(
        &mut self,
        tab_id: u64,
        plan: SessionPlan,
        auth: SshAuthMaterial,
        jump: Option<JumpConnection>,
        mode: SshMode,
    ) -> Result<(), String> {
        let SessionPlan {
            target,
            transport,
            bastion,
        } = plan;
        let host_id = target.id;
        let bastion_kind = transport.bastion_kind;
        let host_key = host_key_name(&transport);
        let expected_host_key = self.known_hosts.get(&host_key).cloned();
        let jump = jump.map(|connection| {
            let host_key = host_key_name(&connection.host);
            let expected_host_key = self.known_hosts.get(&host_key).cloned();
            PreparedJump {
                connection,
                host_key,
                expected_host_key,
            }
        });
        let event_tx = self.event_tx.clone();
        let sftp_sessions = self.sftp_sessions.clone();
        let (command_tx, command_rx) = tokio_mpsc::unbounded_channel();
        let thread_name = format!("rshell-ssh-{tab_id}");
        std::thread::Builder::new()
            .name(thread_name)
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        let _ = event_tx.send(SshEvent::ConnectFailed {
                            tab_id,
                            host_id,
                            message: format!("Could not start SSH runtime: {error}"),
                        });
                        return;
                    }
                };
                runtime.block_on(run_worker(WorkerRequest {
                    tab_id,
                    target,
                    transport,
                    bastion,
                    bastion_kind,
                    host_key,
                    expected_host_key,
                    auth,
                    jump,
                    mode,
                    commands: command_rx,
                    events: event_tx,
                    sftp_sessions,
                }));
            })
            .map_err(|error| format!("Could not start SSH worker: {error}"))?;

        self.sessions.insert(
            tab_id,
            SessionEntry {
                host_id,
                tx: command_tx,
            },
        );
        Ok(())
    }

    pub fn drain_events(&self) -> Vec<SshEvent> {
        self.events.try_iter().collect()
    }

    pub fn send_input(&self, tab_id: u64, data: Vec<u8>) -> bool {
        self.send(tab_id, SshCommand::Input(data))
    }

    pub fn resize(&self, tab_id: u64, cols: u32, rows: u32) -> bool {
        self.send(
            tab_id,
            SshCommand::Resize {
                cols: cols.max(20),
                rows: rows.max(8),
            },
        )
    }

    pub fn list_remote(&self, tab_id: u64, path: String) -> bool {
        self.send(tab_id, SshCommand::ListRemote(path))
    }

    pub fn read_remote_file(&self, tab_id: u64, path: String) -> bool {
        self.send(tab_id, SshCommand::ReadRemoteFile(path))
    }

    pub fn save_remote_file(&self, tab_id: u64, path: String, content: String) -> bool {
        self.send(tab_id, SshCommand::SaveRemoteFile { path, content })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upload(
        &self,
        tab_id: u64,
        transfer_id: u64,
        local_path: String,
        remote_path: String,
        total_bytes: u64,
        conflict: TransferConflict,
        resume: bool,
    ) -> bool {
        let control = self.register_transfer_control(transfer_id);
        let accepted = self.send(
            tab_id,
            SshCommand::Upload {
                transfer_id,
                local_path,
                remote_path,
                total_bytes,
                conflict,
                resume,
                control,
            },
        );
        if !accepted {
            self.remove_transfer_control(transfer_id);
        }
        accepted
    }

    #[allow(clippy::too_many_arguments)]
    pub fn download(
        &self,
        tab_id: u64,
        transfer_id: u64,
        remote_path: String,
        local_path: String,
        total_bytes: u64,
        conflict: TransferConflict,
        resume: bool,
    ) -> bool {
        let control = self.register_transfer_control(transfer_id);
        let accepted = self.send(
            tab_id,
            SshCommand::Download {
                transfer_id,
                remote_path,
                local_path,
                total_bytes,
                conflict,
                resume,
                control,
            },
        );
        if !accepted {
            self.remove_transfer_control(transfer_id);
        }
        accepted
    }

    #[allow(clippy::too_many_arguments)]
    pub fn copy_remote_to_remote(
        &self,
        transfer_id: u64,
        source_session_id: u64,
        source_path: String,
        destination_session_id: u64,
        destination_path: String,
        total_bytes: u64,
        conflict: TransferConflict,
        resume: bool,
    ) -> bool {
        let (source, destination) = {
            let Ok(sessions) = self.sftp_sessions.lock() else {
                return false;
            };
            let Some(source) = sessions.get(&source_session_id).cloned() else {
                return false;
            };
            let Some(destination) = sessions.get(&destination_session_id).cloned() else {
                return false;
            };
            (source, destination)
        };
        let events = self.event_tx.clone();
        let control = self.register_transfer_control(transfer_id);
        let controls = self.transfer_controls.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("rshell-sftp-copy-{transfer_id}"))
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        if let Ok(mut controls) = controls.lock() {
                            controls.remove(&transfer_id);
                        }
                        let _ = events.send(SshEvent::TransferFailed {
                            transfer_id,
                            message: format!("Could not start remote copy runtime: {error}"),
                        });
                        return;
                    }
                };
                runtime.block_on(async move {
                    if let Err(error) = copy_between_remote(
                        source,
                        destination,
                        transfer_id,
                        source_path,
                        destination_path,
                        total_bytes,
                        conflict,
                        resume,
                        events.clone(),
                        &control,
                    )
                    .await
                    {
                        let _ = events.send(if error == TRANSFER_CANCELLED {
                            SshEvent::TransferCancelled { transfer_id }
                        } else {
                            SshEvent::TransferFailed {
                                transfer_id,
                                message: error,
                            }
                        });
                    }
                    if let Ok(mut controls) = controls.lock() {
                        controls.remove(&transfer_id);
                    }
                });
            });
        if spawned.is_err() {
            self.remove_transfer_control(transfer_id);
        }
        spawned.is_ok()
    }

    pub fn stage_remote_paths_for_clipboard(
        &self,
        request_id: u64,
        session_id: u64,
        remote_paths: Vec<String>,
    ) -> bool {
        let sftp = {
            let Ok(sessions) = self.sftp_sessions.lock() else {
                return false;
            };
            let Some(sftp) = sessions.get(&session_id).cloned() else {
                return false;
            };
            sftp
        };
        let events = self.event_tx.clone();
        std::thread::Builder::new()
            .name(format!("rshell-clipboard-files-{request_id}"))
            .spawn(move || {
                let result = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|error| format!("Could not start clipboard runtime: {error}"))
                    .and_then(|runtime| {
                        runtime.block_on(stage_remote_files_for_clipboard(sftp, &remote_paths))
                    });
                match result {
                    Ok(paths) => {
                        let _ = events.send(SshEvent::ClipboardFilesReady { request_id, paths });
                    }
                    Err(message) => {
                        let _ = events.send(SshEvent::ClipboardFilesFailed {
                            request_id,
                            message,
                        });
                    }
                }
            })
            .is_ok()
    }

    pub fn pause_transfer(&self, transfer_id: u64) -> bool {
        self.transfer_controls
            .lock()
            .ok()
            .and_then(|controls| controls.get(&transfer_id).map(|control| control.pause()))
            .unwrap_or(false)
    }

    pub fn resume_transfer(&self, transfer_id: u64) -> bool {
        self.transfer_controls
            .lock()
            .ok()
            .and_then(|controls| controls.get(&transfer_id).map(|control| control.resume()))
            .unwrap_or(false)
    }

    pub fn cancel_transfer(&self, transfer_id: u64) -> bool {
        let Some(control) = self
            .transfer_controls
            .lock()
            .ok()
            .and_then(|controls| controls.get(&transfer_id).cloned())
        else {
            return false;
        };
        control.cancel();
        true
    }

    pub fn finish_transfer(&self, transfer_id: u64) {
        self.remove_transfer_control(transfer_id);
    }

    fn register_transfer_control(&self, transfer_id: u64) -> Arc<TransferControl> {
        let mut controls = self
            .transfer_controls
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        controls
            .entry(transfer_id)
            .or_insert_with(|| Arc::new(TransferControl::new()))
            .clone()
    }

    fn remove_transfer_control(&self, transfer_id: u64) {
        if let Ok(mut controls) = self.transfer_controls.lock() {
            controls.remove(&transfer_id);
        }
    }

    pub fn set_remote_permissions(&self, tab_id: u64, path: String, mode: String) -> bool {
        self.send(tab_id, SshCommand::SetPermissions { path, mode })
    }

    pub fn create_remote_directory(&self, tab_id: u64, path: String) -> bool {
        self.send(tab_id, SshCommand::CreateDirectory(path))
    }

    pub fn ensure_remote_directory(&self, tab_id: u64, path: String) -> bool {
        self.send(tab_id, SshCommand::EnsureDirectory(path))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start_tunnel(
        &self,
        tab_id: u64,
        tunnel_id: u64,
        mode: TunnelMode,
        bind_address: String,
        bind_port: u16,
        target_host: String,
        target_port: u16,
    ) -> bool {
        self.send(
            tab_id,
            SshCommand::StartTunnel {
                tunnel_id,
                mode,
                bind_address,
                bind_port,
                target_host,
                target_port,
            },
        )
    }

    pub fn stop_tunnel(&self, tab_id: u64, tunnel_id: u64) -> bool {
        self.send(tab_id, SshCommand::StopTunnel { tunnel_id })
    }

    pub fn rename_remote_entry(&self, tab_id: u64, old_path: String, new_path: String) -> bool {
        self.send(tab_id, SshCommand::RenameEntry { old_path, new_path })
    }

    pub fn remove_remote_entry(&self, tab_id: u64, path: String, is_dir: bool) -> bool {
        self.send(tab_id, SshCommand::RemoveEntry { path, is_dir })
    }

    pub fn hash_remote(&self, tab_id: u64, path: String) -> bool {
        self.send(tab_id, SshCommand::HashRemote(path))
    }

    pub fn close_tab(&mut self, tab_id: u64) {
        if let Ok(mut sessions) = self.sftp_sessions.lock() {
            sessions.remove(&tab_id);
        }
        if let Some(session) = self.sessions.remove(&tab_id) {
            let _ = session.tx.send(SshCommand::Disconnect);
        }
    }

    pub fn forget_session(&mut self, tab_id: u64) {
        self.sessions.remove(&tab_id);
        if let Ok(mut sessions) = self.sftp_sessions.lock() {
            sessions.remove(&tab_id);
        }
    }

    pub fn session_count_for_host(&self, host_id: u64) -> usize {
        self.sessions
            .values()
            .filter(|session| session.host_id == host_id)
            .count()
    }

    pub fn session_tab_ids_for_host(&self, host_id: u64) -> Vec<u64> {
        self.sessions
            .iter()
            .filter_map(|(tab_id, session)| (session.host_id == host_id).then_some(*tab_id))
            .collect()
    }

    pub fn has_session(&self, tab_id: u64) -> bool {
        self.sessions.contains_key(&tab_id)
    }

    pub fn disconnect_host(&mut self, host_id: u64) {
        let tab_ids = self
            .sessions
            .iter()
            .filter_map(|(tab_id, session)| (session.host_id == host_id).then_some(*tab_id))
            .collect::<Vec<_>>();
        for tab_id in tab_ids {
            self.close_tab(tab_id);
        }
    }

    pub fn shutdown(&mut self) {
        let tab_ids = self.sessions.keys().copied().collect::<Vec<_>>();
        for tab_id in tab_ids {
            self.close_tab(tab_id);
        }
    }

    fn send(&self, tab_id: u64, command: SshCommand) -> bool {
        self.sessions
            .get(&tab_id)
            .is_some_and(|session| session.tx.send(command).is_ok())
    }
}

#[derive(Clone, Debug)]
struct RemoteForwardTarget {
    local_host: String,
    local_port: u16,
}

struct ClientHandler {
    tab_id: u64,
    host_key: String,
    expected_host_key: Option<String>,
    event_tx: Sender<SshEvent>,
    remote_forwards: Arc<Mutex<HashMap<u16, RemoteForwardTarget>>>,
}

impl client::Handler for ClientHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let fingerprint = server_public_key
            .public_key()
            .fingerprint(HashAlg::Sha256)
            .to_string();
        let mismatch = self
            .expected_host_key
            .as_ref()
            .is_some_and(|expected| expected != &fingerprint);
        let _ = self.event_tx.send(SshEvent::HostKey {
            tab_id: self.tab_id,
            host_key: self.host_key.clone(),
            fingerprint,
            trusted: !mismatch,
            mismatch,
        });
        Ok(!mismatch)
    }

    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: russh::Channel<client::Msg>,
        _connected_address: &str,
        connected_port: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: client::ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        let target = self
            .remote_forwards
            .lock()
            .ok()
            .and_then(|forwards| forward_target(&forwards, connected_port));
        let Some(target) = target else {
            reply.reject(russh::ChannelOpenFailure::ConnectFailed).await;
            return Ok(());
        };
        reply.accept().await;
        tokio::spawn(async move {
            let Ok(mut stream) =
                tokio::net::TcpStream::connect((target.local_host.as_str(), target.local_port))
                    .await
            else {
                return;
            };
            let mut channel = channel.into_stream();
            let _ = tokio::io::copy_bidirectional(&mut stream, &mut channel).await;
        });
        Ok(())
    }
}

fn forward_target(
    forwards: &HashMap<u16, RemoteForwardTarget>,
    port: u32,
) -> Option<RemoteForwardTarget> {
    let port = u16::try_from(port).ok()?;
    forwards.get(&port).cloned()
}

async fn socks5_target(stream: &mut tokio::net::TcpStream) -> Option<(String, u16)> {
    let mut greeting = [0_u8; 2];
    stream.read_exact(&mut greeting).await.ok()?;
    if greeting[0] != 5 {
        return None;
    }
    let mut methods = vec![0_u8; usize::from(greeting[1])];
    stream.read_exact(&mut methods).await.ok()?;
    stream.write_all(&[5, 0]).await.ok()?;

    let mut request = [0_u8; 4];
    stream.read_exact(&mut request).await.ok()?;
    if request[0] != 5 || request[1] != 1 {
        let _ = stream.write_all(&[5, 7, 0, 1, 0, 0, 0, 0, 0, 0]).await;
        return None;
    }
    let host = match request[3] {
        1 => {
            let mut address = [0_u8; 4];
            stream.read_exact(&mut address).await.ok()?;
            std::net::Ipv4Addr::from(address).to_string()
        }
        3 => {
            let mut length = [0_u8; 1];
            stream.read_exact(&mut length).await.ok()?;
            let mut name = vec![0_u8; usize::from(length[0])];
            stream.read_exact(&mut name).await.ok()?;
            String::from_utf8_lossy(&name).into_owned()
        }
        4 => {
            let mut address = [0_u8; 16];
            stream.read_exact(&mut address).await.ok()?;
            std::net::Ipv6Addr::from(address).to_string()
        }
        _ => return None,
    };
    let mut port = [0_u8; 2];
    stream.read_exact(&mut port).await.ok()?;
    Some((host, u16::from_be_bytes(port)))
}

struct LocalPty {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
    reader: Box<dyn Read + Send>,
}

#[cfg(windows)]
fn spawn_wsl_pty(host: &Host, cols: u32, rows: u32) -> Result<LocalPty, String> {
    let pty_system = portable_pty::native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: rows.clamp(8, u32::from(u16::MAX)) as u16,
            cols: cols.clamp(20, u32::from(u16::MAX)) as u16,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|error| format!("Could not open WSL PTY: {error}"))?;

    let mut command = CommandBuilder::new("wsl.exe");
    if let Some(distro) = host.wsl_distro.as_deref().filter(|value| !value.is_empty()) {
        command.arg("-d");
        command.arg(distro);
    }
    command.arg("--cd");
    command.arg("~");
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");

    let child = pair
        .slave
        .spawn_command(command)
        .map_err(|error| format!("Could not start WSL shell: {error}"))?;
    let reader = pair
        .master
        .try_clone_reader()
        .map_err(|error| format!("Could not read WSL PTY: {error}"))?;
    let writer = pair
        .master
        .take_writer()
        .map_err(|error| format!("Could not write to WSL PTY: {error}"))?;

    Ok(LocalPty {
        master: pair.master,
        writer,
        child,
        reader,
    })
}

#[cfg(not(windows))]
fn spawn_wsl_pty(_host: &Host, _cols: u32, _rows: u32) -> Result<LocalPty, String> {
    Err("WSL sessions are only available on Windows".to_owned())
}

fn run_local_shell(
    tab_id: u64,
    host: Host,
    cols: u32,
    rows: u32,
    mut commands: tokio_mpsc::UnboundedReceiver<SshCommand>,
    events: Sender<SshEvent>,
) {
    let host_id = host.id;
    let started = Instant::now();
    let pty = match spawn_wsl_pty(&host, cols, rows) {
        Ok(pty) => pty,
        Err(message) => {
            let _ = events.send(SshEvent::ConnectFailed {
                tab_id,
                host_id,
                message,
            });
            return;
        }
    };
    let LocalPty {
        master,
        mut writer,
        mut child,
        mut reader,
    } = pty;

    let _ = events.send(SshEvent::Connected {
        tab_id,
        host_id,
        latency_ms: started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32,
    });

    let reader_events = events.clone();
    std::thread::spawn(move || {
        let mut buffer = [0_u8; 8192];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => {
                    if reader_events
                        .send(SshEvent::TerminalData {
                            tab_id,
                            data: buffer[..read].to_vec(),
                        })
                        .is_err()
                    {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        let _ = reader_events.send(SshEvent::TerminalClosed {
            tab_id,
            host_id,
            message: "WSL shell closed".to_owned(),
        });
    });

    while let Some(command) = commands.blocking_recv() {
        match command {
            SshCommand::Input(data) => {
                if writer
                    .write_all(&data)
                    .and_then(|_| writer.flush())
                    .is_err()
                {
                    break;
                }
            }
            SshCommand::Resize { cols, rows } => {
                let _ = master.resize(PtySize {
                    rows: rows.clamp(8, u32::from(u16::MAX)) as u16,
                    cols: cols.clamp(20, u32::from(u16::MAX)) as u16,
                    pixel_width: 0,
                    pixel_height: 0,
                });
            }
            SshCommand::Disconnect => {
                let _ = child.kill();
                break;
            }
            _ => {}
        }
    }
    let _ = child.kill();
}

struct Worker {
    tab_id: u64,
    host: Host,
    events: Sender<SshEvent>,
    sftp_sessions: Arc<Mutex<HashMap<u64, Arc<SftpSession>>>>,
    session: client::Handle<ClientHandler>,
    _jump_session: Option<client::Handle<ClientHandler>>,
    terminal_writer: Option<ChannelWriteHalf<client::Msg>>,
    terminal_output: Option<tokio_mpsc::UnboundedReceiver<Vec<u8>>>,
    sftp: Option<Arc<SftpSession>>,
    home: String,
    tunnels: HashMap<u64, TunnelRuntime>,
    remote_forwards: Arc<Mutex<HashMap<u16, RemoteForwardTarget>>>,
    bastion_driver: Option<Box<dyn BastionDriver>>,
    bastion_context: Option<BastionContext>,
    bastion: Option<BastionRuntime>,
}

struct BastionRuntime {
    driver: Box<dyn BastionDriver>,
    context: BastionContext,
    parser: vt100::Parser,
    dirty: bool,
    paused: bool,
    last_activity: Instant,
}

enum TunnelRuntime {
    Listener(tokio::task::JoinHandle<()>),
    Remote { bind_address: String, port: u16 },
}

struct ForwardRequest {
    target_host: String,
    target_port: u16,
    reply: tokio::sync::oneshot::Sender<Result<russh::ChannelStream<client::Msg>, String>>,
}

struct PreparedJump {
    connection: JumpConnection,
    host_key: String,
    expected_host_key: Option<String>,
}

struct WorkerRequest {
    tab_id: u64,
    target: Host,
    transport: Host,
    bastion: Option<BastionContext>,
    bastion_kind: BastionKind,
    host_key: String,
    expected_host_key: Option<String>,
    auth: SshAuthMaterial,
    jump: Option<PreparedJump>,
    mode: SshMode,
    commands: tokio_mpsc::UnboundedReceiver<SshCommand>,
    events: Sender<SshEvent>,
    sftp_sessions: Arc<Mutex<HashMap<u64, Arc<SftpSession>>>>,
}

async fn run_worker(request: WorkerRequest) {
    let WorkerRequest {
        tab_id,
        target,
        transport,
        bastion,
        bastion_kind,
        host_key,
        expected_host_key,
        auth,
        jump,
        mode,
        mut commands,
        events,
        sftp_sessions,
    } = request;
    let host_id = target.id;
    let started = Instant::now();
    let remote_forwards: Arc<Mutex<HashMap<u16, RemoteForwardTarget>>> =
        Arc::new(Mutex::new(HashMap::new()));
    let handler = ClientHandler {
        tab_id,
        host_key,
        expected_host_key,
        event_tx: events.clone(),
        remote_forwards: remote_forwards.clone(),
    };
    let config = Arc::new(client::Config {
        client_id: russh::SshId::Standard(std::borrow::Cow::Borrowed("SSH-2.0-RShell_0.1")),
        keepalive_interval: (transport.keep_alive > 0)
            .then_some(Duration::from_secs(u64::from(transport.keep_alive))),
        keepalive_max: 3,
        nodelay: true,
        ..Default::default()
    });

    let (mut session, jump_session) =
        match connect_session(config, &transport, handler, jump, events.clone(), tab_id).await {
            Ok(pair) => pair,
            Err(message) => {
                let _ = events.send(SshEvent::ConnectFailed {
                    tab_id,
                    host_id,
                    message,
                });
                return;
            }
        };

    if let Err(error) = authenticate(&mut session, &transport, auth).await {
        let _ = events.send(SshEvent::ConnectFailed {
            tab_id,
            host_id,
            message: error,
        });
        return;
    }

    let latency_ms = started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
    let _ = events.send(SshEvent::Connected {
        tab_id,
        host_id,
        latency_ms,
    });

    let bastion_enabled = bastion.is_some();
    let bastion_driver = if bastion_enabled {
        bastion::driver_for(bastion_kind)
    } else {
        None
    };
    let mut worker = Worker {
        tab_id,
        host: target,
        events: events.clone(),
        sftp_sessions,
        session,
        _jump_session: jump_session,
        terminal_writer: None,
        terminal_output: None,
        sftp: None,
        home: "/".to_owned(),
        tunnels: HashMap::new(),
        remote_forwards,
        bastion_driver,
        bastion_context: bastion,
        bastion: None,
    };

    let initial = match mode {
        SshMode::Terminal { cols, rows } => worker.open_terminal(cols, rows).await,
        SshMode::Sftp => worker.open_sftp().await,
    };
    if let Err(error) = initial {
        let _ = events.send(SshEvent::ConnectFailed {
            tab_id,
            host_id,
            message: error,
        });
        return;
    }

    if let Some(runtime) = worker.bastion.as_mut() {
        if matches!(
            bastion_kind,
            BastionKind::Manual | BastionKind::QiAnXin | BastionKind::H3c
        ) {
            runtime.paused = true;
            let _ = events.send(SshEvent::BastionState {
                tab_id,
                phase: BastionPhase::Manual,
                reason: None,
                paused: false,
            });
            let _ = events.send(SshEvent::SessionReady { tab_id, host_id });
        }
    }

    // Re-check the ambiguous families as well: Deepin, UOS and Kylin often
    // advertise a debian/ubuntu ID_LIKE, so older detections may have stored
    // them as Debian or Ubuntu before those distributions were recognized.
    let needs_os_detection = !bastion_enabled
        && matches!(
            worker.host.os,
            HostOs::Unknown | HostOs::Linux | HostOs::Debian | HostOs::Ubuntu
        );
    if needs_os_detection {
        if let Ok(Some(os)) = tokio::time::timeout(Duration::from_secs(6), worker.detect_os()).await
        {
            let _ = events.send(SshEvent::OsDetected { host_id, os });
        }
    }

    let (forward_tx, mut forward_rx) = tokio_mpsc::unbounded_channel::<ForwardRequest>();
    let mut latency_timer = tokio::time::interval(Duration::from_secs(15));
    latency_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    latency_timer.tick().await;
    let mut terminal_output = worker.terminal_output.take();
    let mut bastion_tick = tokio::time::interval(Duration::from_millis(100));
    bastion_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    bastion_tick.tick().await;
    loop {
        let command = tokio::select! {
            command = commands.recv() => {
                let Some(command) = command else { break };
                command
            }
            data = async {
                match terminal_output.as_mut() {
                    Some(receiver) => receiver.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                match data {
                    Some(data) => {
                        if let Some(runtime) = worker.bastion.as_mut() {
                            runtime.parser.process(&data);
                            runtime.dirty = true;
                            runtime.last_activity = Instant::now();
                        }
                    }
                    None => terminal_output = None,
                }
                continue;
            }
            _ = bastion_tick.tick() => {
                worker.poll_bastion().await;
                continue;
            }
            _ = latency_timer.tick() => {
                let probe = Instant::now();
                if tokio::time::timeout(
                    Duration::from_secs(8),
                    worker.session.send_ping(),
                )
                .await
                .is_ok()
                {
                    let latency_ms =
                        probe.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
                    let _ = events.send(SshEvent::Latency {
                        host_id,
                        latency_ms,
                    });
                }
                continue;
            }
            Some(request) = forward_rx.recv() => {
                match worker
                    .session
                    .channel_open_direct_tcpip(
                        request.target_host,
                        u32::from(request.target_port),
                        "127.0.0.1",
                        0,
                    )
                    .await
                {
                    Ok(channel) => {
                        let _ = request.reply.send(Ok(channel.into_stream()));
                    }
                    Err(error) => {
                        let _ = request.reply.send(Err(error.to_string()));
                    }
                }
                continue;
            }
        };
        match command {
            SshCommand::Input(data) => {
                if let Some(runtime) = worker.bastion.as_mut() {
                    if !runtime.paused
                        && matches!(
                            runtime.driver.phase(),
                            BastionPhase::WaitingForAsset
                                | BastionPhase::WaitingForUsername
                                | BastionPhase::WaitingForPassword
                                | BastionPhase::WaitingForShell
                        )
                    {
                        let reason = "Manual input paused automatic login".to_owned();
                        runtime.paused = true;
                        let action = runtime.driver.force_pause(&reason);
                        if let DriverAction::Pause { phase, reason } = action {
                            let _ = worker.events.send(SshEvent::BastionState {
                                tab_id,
                                phase,
                                reason: Some(reason),
                                paused: true,
                            });
                        }
                    }
                }
                if let Some(writer) = &worker.terminal_writer {
                    let _ = writer.data_bytes(data).await;
                }
            }
            SshCommand::Resize { cols, rows } => {
                if let Some(runtime) = worker.bastion.as_mut() {
                    runtime.parser.screen_mut().set_size(
                        rows.clamp(8, u32::from(u16::MAX)) as u16,
                        cols.clamp(20, u32::from(u16::MAX)) as u16,
                    );
                }
                if let Some(writer) = &worker.terminal_writer {
                    let _ = writer
                        .window_change(cols, rows, cols.saturating_mul(8), rows.saturating_mul(17))
                        .await;
                }
            }
            SshCommand::BastionResume => {
                if let Some(runtime) = worker.bastion.as_mut() {
                    runtime.paused = false;
                    runtime.dirty = true;
                    runtime.last_activity = Instant::now();
                    let phase = runtime.driver.resume();
                    let _ = worker.events.send(SshEvent::BastionState {
                        tab_id,
                        phase,
                        reason: None,
                        paused: false,
                    });
                }
            }
            SshCommand::BastionCancel => {
                if let Some(runtime) = worker.bastion.as_mut() {
                    runtime.paused = true;
                    runtime.driver.cancel();
                    let _ = worker.events.send(SshEvent::BastionState {
                        tab_id,
                        phase: BastionPhase::Cancelled,
                        reason: None,
                        paused: true,
                    });
                }
            }
            SshCommand::ListRemote(path) => {
                if let Err(error) = worker.list_remote(path).await {
                    let _ = worker.events.send(SshEvent::RemoteError {
                        tab_id,
                        path: ".".to_owned(),
                        message: error,
                    });
                }
            }
            SshCommand::ReadRemoteFile(path) => {
                if let Err(error) = worker.read_remote_file(path).await {
                    let _ = worker.events.send(SshEvent::Notice {
                        tab_id,
                        level: LogLevel::Error,
                        message: error,
                    });
                }
            }
            SshCommand::SaveRemoteFile { path, content } => {
                match worker.save_remote_file(path.clone(), content).await {
                    Ok(()) => {
                        let _ = worker.events.send(SshEvent::FileSaved { tab_id, path });
                    }
                    Err(error) => {
                        let _ = worker.events.send(SshEvent::Notice {
                            tab_id,
                            level: LogLevel::Error,
                            message: error,
                        });
                    }
                }
            }
            SshCommand::Upload {
                transfer_id,
                local_path,
                remote_path,
                total_bytes,
                conflict,
                resume,
                control,
            } => {
                if let Some(sftp) = worker.sftp.clone() {
                    let events = worker.events.clone();
                    tokio::spawn(async move {
                        if let Err(error) = upload_file(
                            sftp,
                            transfer_id,
                            local_path,
                            remote_path,
                            total_bytes,
                            conflict,
                            resume,
                            events.clone(),
                            &control,
                        )
                        .await
                        {
                            let _ = events.send(if error == TRANSFER_CANCELLED {
                                SshEvent::TransferCancelled { transfer_id }
                            } else {
                                SshEvent::TransferFailed {
                                    transfer_id,
                                    message: error,
                                }
                            });
                        }
                    });
                } else {
                    let _ = worker.events.send(SshEvent::TransferFailed {
                        transfer_id,
                        message: "SFTP channel is not available".to_owned(),
                    });
                }
            }
            SshCommand::Download {
                transfer_id,
                remote_path,
                local_path,
                total_bytes,
                conflict,
                resume,
                control,
            } => {
                if let Some(sftp) = worker.sftp.clone() {
                    let events = worker.events.clone();
                    tokio::spawn(async move {
                        if let Err(error) = download_file(
                            sftp,
                            transfer_id,
                            remote_path,
                            local_path,
                            total_bytes,
                            conflict,
                            resume,
                            events.clone(),
                            &control,
                        )
                        .await
                        {
                            let _ = events.send(if error == TRANSFER_CANCELLED {
                                SshEvent::TransferCancelled { transfer_id }
                            } else {
                                SshEvent::TransferFailed {
                                    transfer_id,
                                    message: error,
                                }
                            });
                        }
                    });
                } else {
                    let _ = worker.events.send(SshEvent::TransferFailed {
                        transfer_id,
                        message: "SFTP channel is not available".to_owned(),
                    });
                }
            }
            SshCommand::SetPermissions { path, mode } => {
                match worker.set_permissions(path.clone(), &mode).await {
                    Ok(()) => {
                        let _ =
                            worker
                                .events
                                .send(SshEvent::PermissionsChanged { tab_id, path, mode });
                    }
                    Err(error) => {
                        let _ = worker.events.send(SshEvent::Notice {
                            tab_id,
                            level: LogLevel::Error,
                            message: error,
                        });
                    }
                }
            }
            SshCommand::CreateDirectory(path) => {
                match worker.create_directory(path.clone()).await {
                    Ok(()) => {
                        let _ = worker.events.send(SshEvent::SftpChanged {
                            tab_id,
                            directory: parent_remote_path(&path),
                            message: format!("Created remote folder {path}"),
                        });
                    }
                    Err(error) => {
                        let _ = worker.events.send(SshEvent::Notice {
                            tab_id,
                            level: LogLevel::Error,
                            message: error,
                        });
                    }
                }
            }
            SshCommand::EnsureDirectory(path) => {
                if let Err(error) = worker.ensure_directory(path.clone()).await {
                    let _ = worker.events.send(SshEvent::Notice {
                        tab_id,
                        level: LogLevel::Error,
                        message: error,
                    });
                }
            }
            SshCommand::RenameEntry { old_path, new_path } => {
                match worker
                    .rename_entry(old_path.clone(), new_path.clone())
                    .await
                {
                    Ok(()) => {
                        let _ = worker.events.send(SshEvent::SftpChanged {
                            tab_id,
                            directory: parent_remote_path(&old_path),
                            message: format!("Renamed {old_path} to {new_path}"),
                        });
                    }
                    Err(error) => {
                        let _ = worker.events.send(SshEvent::Notice {
                            tab_id,
                            level: LogLevel::Error,
                            message: error,
                        });
                    }
                }
            }
            SshCommand::RemoveEntry { path, is_dir } => {
                match worker.remove_entry(path.clone(), is_dir).await {
                    Ok(()) => {
                        let _ = worker.events.send(SshEvent::SftpChanged {
                            tab_id,
                            directory: parent_remote_path(&path),
                            message: format!("Deleted remote entry {path}"),
                        });
                    }
                    Err(error) => {
                        let _ = worker.events.send(SshEvent::Notice {
                            tab_id,
                            level: LogLevel::Error,
                            message: error,
                        });
                    }
                }
            }
            SshCommand::HashRemote(path) => match worker.hash_remote(&path).await {
                Ok(hashes) => {
                    let _ = worker.events.send(SshEvent::HashResult {
                        tab_id,
                        path,
                        hashes,
                    });
                }
                Err(error) => {
                    let _ = worker.events.send(SshEvent::Notice {
                        tab_id,
                        level: LogLevel::Error,
                        message: error,
                    });
                }
            },
            SshCommand::StartTunnel {
                tunnel_id,
                mode,
                bind_address,
                bind_port,
                target_host,
                target_port,
            } => {
                worker.stop_tunnel(tunnel_id).await;
                if mode == TunnelMode::Remote {
                    match worker
                        .session
                        .tcpip_forward(bind_address.clone(), u32::from(bind_port))
                        .await
                    {
                        Ok(_) => {
                            if let Ok(mut forwards) = worker.remote_forwards.lock() {
                                forwards.insert(
                                    bind_port,
                                    RemoteForwardTarget {
                                        local_host: target_host,
                                        local_port: target_port,
                                    },
                                );
                            }
                            worker.tunnels.insert(
                                tunnel_id,
                                TunnelRuntime::Remote {
                                    bind_address: bind_address.clone(),
                                    port: bind_port,
                                },
                            );
                            let _ = worker.events.send(SshEvent::TunnelStarted {
                                tunnel_id,
                                local: format!("{bind_address}:{bind_port}"),
                            });
                        }
                        Err(error) => {
                            let _ = worker.events.send(SshEvent::TunnelFailed {
                                tunnel_id,
                                message: format!(
                                    "Could not request remote forward {bind_address}:{bind_port}: {error}"
                                ),
                            });
                        }
                    }
                    continue;
                }
                let bind = format!("{bind_address}:{bind_port}");
                match tokio::net::TcpListener::bind(&bind).await {
                    Ok(listener) => {
                        let local = listener
                            .local_addr()
                            .map(|address| address.to_string())
                            .unwrap_or_else(|_| bind.clone());
                        let forward = forward_tx.clone();
                        let target_host = target_host.clone();
                        let dynamic = mode == TunnelMode::Dynamic;
                        let handle = tokio::spawn(async move {
                            loop {
                                let Ok((mut stream, _)) = listener.accept().await else {
                                    break;
                                };
                                let forward = forward.clone();
                                let target_host = target_host.clone();
                                tokio::spawn(async move {
                                    let target = if dynamic {
                                        let Some(target) = socks5_target(&mut stream).await else {
                                            return;
                                        };
                                        target
                                    } else {
                                        (target_host, target_port)
                                    };
                                    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
                                    if forward
                                        .send(ForwardRequest {
                                            target_host: target.0,
                                            target_port: target.1,
                                            reply: reply_tx,
                                        })
                                        .is_err()
                                    {
                                        return;
                                    }
                                    match reply_rx.await {
                                        Ok(Ok(mut channel)) => {
                                            if dynamic {
                                                let _ = stream
                                                    .write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])
                                                    .await;
                                            }
                                            let _ = tokio::io::copy_bidirectional(
                                                &mut stream,
                                                &mut channel,
                                            )
                                            .await;
                                        }
                                        _ => {
                                            if dynamic {
                                                let _ = stream
                                                    .write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0])
                                                    .await;
                                            }
                                        }
                                    }
                                });
                            }
                        });
                        worker
                            .tunnels
                            .insert(tunnel_id, TunnelRuntime::Listener(handle));
                        let _ = worker
                            .events
                            .send(SshEvent::TunnelStarted { tunnel_id, local });
                    }
                    Err(error) => {
                        let _ = worker.events.send(SshEvent::TunnelFailed {
                            tunnel_id,
                            message: format!("Could not bind {bind}: {error}"),
                        });
                    }
                }
            }
            SshCommand::StopTunnel { tunnel_id } => {
                worker.stop_tunnel(tunnel_id).await;
                let _ = worker.events.send(SshEvent::TunnelStopped { tunnel_id });
            }
            SshCommand::Disconnect => break,
        }
    }

    for (_, runtime) in worker.tunnels.drain() {
        if let TunnelRuntime::Listener(handle) = runtime {
            handle.abort();
        }
    }
    let _ = worker
        .session
        .disconnect(Disconnect::ByApplication, "", "en")
        .await;
    if let Some(jump_session) = &worker._jump_session {
        let _ = jump_session
            .disconnect(Disconnect::ByApplication, "", "en")
            .await;
    }
    let sftp_sessions = worker.sftp_sessions.clone();
    {
        if let Ok(mut sessions) = sftp_sessions.lock() {
            sessions.remove(&tab_id);
        };
    }
}

async fn connect_session(
    config: Arc<client::Config>,
    host: &Host,
    handler: ClientHandler,
    jump: Option<PreparedJump>,
    events: Sender<SshEvent>,
    tab_id: u64,
) -> Result<
    (
        client::Handle<ClientHandler>,
        Option<client::Handle<ClientHandler>>,
    ),
    String,
> {
    let Some(jump) = jump else {
        let session = client::connect(config, (host.ip.as_str(), host.port), handler)
            .await
            .map_err(|error| format!("TCP/SSH handshake failed: {error}"))?;
        return Ok((session, None));
    };
    let jump_name = jump.connection.host.name.clone();
    let jump_handler = ClientHandler {
        tab_id,
        host_key: jump.host_key,
        expected_host_key: jump.expected_host_key,
        event_tx: events,
        remote_forwards: Arc::new(Mutex::new(HashMap::new())),
    };
    let mut jump_session = client::connect(
        config.clone(),
        (jump.connection.host.ip.as_str(), jump.connection.host.port),
        jump_handler,
    )
    .await
    .map_err(|error| format!("Jump host {jump_name} handshake failed: {error}"))?;
    authenticate(
        &mut jump_session,
        &jump.connection.host,
        jump.connection.auth,
    )
    .await
    .map_err(|error| format!("Jump host {jump_name}: {error}"))?;
    let channel = jump_session
        .channel_open_direct_tcpip(host.ip.clone(), u32::from(host.port), "127.0.0.1", 0)
        .await
        .map_err(|error| {
            format!(
                "Jump host {jump_name} could not reach {}: {error}",
                host.address()
            )
        })?;
    let session = client::connect_stream(config, channel.into_stream(), handler)
        .await
        .map_err(|error| format!("SSH handshake through jump host failed: {error}"))?;
    Ok((session, Some(jump_session)))
}

impl Worker {
    async fn poll_bastion(&mut self) {
        let Some(runtime) = self.bastion.as_mut() else {
            return;
        };
        if runtime.paused {
            return;
        }
        let quiet_for = runtime.last_activity.elapsed();
        if runtime.dirty && quiet_for >= Duration::from_millis(150) {
            runtime.dirty = false;
            let action = {
                let screen = ScreenView::new(runtime.parser.screen());
                runtime.driver.next_action(&screen, &runtime.context)
            };
            match action {
                DriverAction::Send { bytes, next } => {
                    runtime.last_activity = Instant::now();
                    if let Some(writer) = &self.terminal_writer {
                        let _ = writer.data_bytes(bytes).await;
                    }
                    let _ = self.events.send(SshEvent::BastionState {
                        tab_id: self.tab_id,
                        phase: next,
                        reason: None,
                        paused: false,
                    });
                }
                DriverAction::Wait => {}
                DriverAction::Ready => {
                    runtime.paused = true;
                    let _ = self.events.send(SshEvent::BastionState {
                        tab_id: self.tab_id,
                        phase: BastionPhase::Ready,
                        reason: None,
                        paused: false,
                    });
                    let _ = self.events.send(SshEvent::SessionReady {
                        tab_id: self.tab_id,
                        host_id: self.host.id,
                    });
                }
                DriverAction::Pause { phase, reason } => {
                    runtime.paused = true;
                    let _ = self.events.send(SshEvent::BastionState {
                        tab_id: self.tab_id,
                        phase,
                        reason: Some(reason),
                        paused: true,
                    });
                }
                DriverAction::Manual { reason } => {
                    runtime.paused = true;
                    let _ = self.events.send(SshEvent::BastionState {
                        tab_id: self.tab_id,
                        phase: BastionPhase::Manual,
                        reason: Some(reason),
                        paused: false,
                    });
                    let _ = self.events.send(SshEvent::SessionReady {
                        tab_id: self.tab_id,
                        host_id: self.host.id,
                    });
                }
            }
            return;
        }
        if quiet_for >= Duration::from_secs(8) {
            let reason = "Timed out waiting for the bastion menu".to_owned();
            runtime.paused = true;
            let action = runtime.driver.force_pause(&reason);
            if let DriverAction::Pause { phase, reason } = action {
                let _ = self.events.send(SshEvent::BastionState {
                    tab_id: self.tab_id,
                    phase,
                    reason: Some(reason),
                    paused: true,
                });
            }
        }
    }

    async fn stop_tunnel(&mut self, tunnel_id: u64) {
        match self.tunnels.remove(&tunnel_id) {
            Some(TunnelRuntime::Listener(handle)) => handle.abort(),
            Some(TunnelRuntime::Remote { bind_address, port }) => {
                let _ = self
                    .session
                    .cancel_tcpip_forward(bind_address, u32::from(port))
                    .await;
                if let Ok(mut forwards) = self.remote_forwards.lock() {
                    forwards.remove(&port);
                }
            }
            None => {}
        }
    }

    async fn detect_os(&self) -> Option<HostOs> {
        let unix = self
            .exec_output(
                "sh -c 'if [ -r /etc/os-release ]; then cat /etc/os-release; else uname -s 2>/dev/null; fi'",
            )
            .await
            .unwrap_or_default();
        let os = HostOs::from_detection_output(&unix);
        if os != HostOs::Unknown {
            return Some(os);
        }

        let windows = self.exec_output("cmd.exe /c ver").await.unwrap_or_default();
        let os = HostOs::from_detection_output(&windows);
        (os != HostOs::Unknown).then_some(os)
    }

    async fn exec_output(&self, command: &str) -> Result<String, String> {
        let mut channel = self
            .session
            .channel_open_session()
            .await
            .map_err(|error| error.to_string())?;
        channel
            .exec(true, command)
            .await
            .map_err(|error| error.to_string())?;

        let mut output = Vec::new();
        while let Some(message) = channel.wait().await {
            match message {
                ChannelMsg::Data { data } => output.extend_from_slice(&data),
                ChannelMsg::ExtendedData { data, .. } => output.extend_from_slice(&data),
                ChannelMsg::ExitStatus { .. } | ChannelMsg::Eof | ChannelMsg::Close => break,
                _ => {}
            }
            if output.len() >= 64 * 1024 {
                break;
            }
        }
        Ok(String::from_utf8_lossy(&output).into_owned())
    }

    async fn open_terminal(&mut self, cols: u32, rows: u32) -> Result<(), String> {
        let channel = self
            .session
            .channel_open_session()
            .await
            .map_err(|error| format!("Could not open terminal channel: {error}"))?;
        channel
            .request_pty(true, "xterm-256color", cols, rows, 0, 0, &[])
            .await
            .map_err(|error| format!("PTY request failed: {error}"))?;
        channel
            .request_shell(true)
            .await
            .map_err(|error| format!("Remote shell request failed: {error}"))?;

        let (mut reader, writer) = channel.split();
        self.terminal_writer = Some(writer);
        let (bastion_tx, bastion_rx) = tokio_mpsc::unbounded_channel::<Vec<u8>>();
        let bastion_feed = if self.bastion_driver.is_some() {
            Some(bastion_tx)
        } else {
            None
        };
        if bastion_feed.is_some() {
            self.terminal_output = Some(bastion_rx);
        }
        if let Some(driver) = self.bastion_driver.take() {
            let context = self.bastion_context.take().unwrap_or(BastionContext {
                asset_selector: String::new(),
                target_user: String::new(),
                target_password: String::new(),
                ready_pattern: None,
            });
            let mut parser = vt100::Parser::new(rows.clamp(8, u32::from(u16::MAX)) as u16, cols.clamp(20, u32::from(u16::MAX)) as u16, 0);
            parser.screen_mut().set_size(
                rows.clamp(8, u32::from(u16::MAX)) as u16,
                cols.clamp(20, u32::from(u16::MAX)) as u16,
            );
            self.bastion = Some(BastionRuntime {
                driver,
                context,
                parser,
                dirty: true,
                paused: false,
                last_activity: Instant::now(),
            });
        }
        let events = self.events.clone();
        let tab_id = self.tab_id;
        let host_id = self.host.id;
        tokio::spawn(async move {
            let mut close_message = "Remote shell closed".to_owned();
            while let Some(message) = reader.wait().await {
                match message {
                    ChannelMsg::Data { data } => {
                        if let Some(feed) = &bastion_feed {
                            let _ = feed.send(data.to_vec());
                        }
                        if events
                            .send(SshEvent::TerminalData {
                                tab_id,
                                data: data.to_vec(),
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                    ChannelMsg::ExtendedData { data, .. } => {
                        if let Some(feed) = &bastion_feed {
                            let _ = feed.send(data.to_vec());
                        }
                        if events
                            .send(SshEvent::TerminalData {
                                tab_id,
                                data: data.to_vec(),
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                    ChannelMsg::ExitStatus { exit_status } => {
                        close_message = format!("Remote shell exited with status {exit_status}");
                    }
                    ChannelMsg::ExitSignal { .. } => {
                        close_message = "Remote shell terminated by signal".to_owned();
                    }
                    ChannelMsg::Eof | ChannelMsg::Close => break,
                    _ => {}
                }
            }
            let _ = events.send(SshEvent::TerminalClosed {
                tab_id,
                host_id,
                message: close_message,
            });
        });
        Ok(())
    }

    async fn open_sftp(&mut self) -> Result<(), String> {
        let sftp = self.ensure_sftp().await?;
        let home = sftp
            .canonicalize(".")
            .await
            .map_err(|error| format!("Could not resolve remote home: {error}"))?;
        self.home = home.clone();
        let _ = self.events.send(SshEvent::SftpHome {
            tab_id: self.tab_id,
            path: home.clone(),
        });
        self.list_remote(home).await
    }

    async fn ensure_sftp(&mut self) -> Result<Arc<SftpSession>, String> {
        if let Some(sftp) = &self.sftp {
            return Ok(sftp.clone());
        }
        let channel = self
            .session
            .channel_open_session()
            .await
            .map_err(|error| format!("Could not open SFTP channel: {error}"))?;
        channel
            .request_subsystem(true, "sftp")
            .await
            .map_err(|error| format!("SFTP subsystem request failed: {error}"))?;
        let sftp = SftpSession::new(channel.into_stream())
            .await
            .map_err(|error| format!("SFTP initialization failed: {error}"))?;
        sftp.set_timeout(30);
        let sftp = Arc::new(sftp);
        if let Ok(mut sessions) = self.sftp_sessions.lock() {
            sessions.insert(self.tab_id, sftp.clone());
        }
        self.sftp = Some(sftp.clone());
        Ok(sftp)
    }

    async fn list_remote(&mut self, path: String) -> Result<(), String> {
        let sftp = self.ensure_sftp().await?;
        let path = if path.trim().is_empty() || path == "." {
            self.home.clone()
        } else {
            path
        };
        let entries = sftp
            .read_dir(path.clone())
            .await
            .map_err(|error| format!("Could not list {path}: {error}"))?
            .map(remote_entry)
            .collect::<Vec<_>>();
        let _ = self.events.send(SshEvent::RemoteEntries {
            tab_id: self.tab_id,
            path,
            entries,
        });
        Ok(())
    }

    async fn read_remote_file(&self, path: String) -> Result<(), String> {
        let sftp = self
            .sftp
            .as_ref()
            .ok_or_else(|| "SFTP channel is not available".to_owned())?;
        let bytes = sftp
            .read(path.clone())
            .await
            .map_err(|error| format!("Could not read {path}: {error}"))?;
        let max_bytes = 1024 * 1024;
        if bytes.len() > max_bytes * 8 {
            return Err(format!(
                "File is too large to open in the built-in editor ({} bytes)",
                bytes.len()
            ));
        }
        let truncated = bytes.len() > max_bytes;
        let content = String::from_utf8_lossy(&bytes[..bytes.len().min(max_bytes)]).into_owned();
        let _ = self.events.send(SshEvent::FileContent {
            tab_id: self.tab_id,
            path,
            content,
            truncated,
        });
        Ok(())
    }

    async fn save_remote_file(&self, path: String, content: String) -> Result<(), String> {
        let sftp = self
            .sftp
            .as_ref()
            .ok_or_else(|| "SFTP channel is not available".to_owned())?;
        let mut file = sftp
            .open_with_flags(
                path.clone(),
                OpenFlags::CREATE | OpenFlags::TRUNCATE | OpenFlags::WRITE,
            )
            .await
            .map_err(|error| format!("Could not open {path}: {error}"))?;
        file.write_all(content.as_bytes())
            .await
            .map_err(|error| format!("Could not write {path}: {error}"))?;
        file.close()
            .await
            .map_err(|error| format!("Could not close {path}: {error}"))
    }

    async fn set_permissions(&self, path: String, mode: &str) -> Result<(), String> {
        let sftp = self
            .sftp
            .as_ref()
            .ok_or_else(|| "SFTP channel is not available".to_owned())?;
        let mode = u32::from_str_radix(mode.trim_start_matches("0o"), 8)
            .map_err(|_| format!("Invalid permission mode: {mode}"))?;
        let mut attributes = FileAttributes::empty();
        attributes.permissions = Some(mode);
        sftp.set_metadata(path.clone(), attributes)
            .await
            .map_err(|error| format!("chmod failed for {path}: {error}"))
    }

    async fn create_directory(&self, path: String) -> Result<(), String> {
        let sftp = self
            .sftp
            .as_ref()
            .ok_or_else(|| "SFTP channel is not available".to_owned())?;
        sftp.create_dir(path.clone())
            .await
            .map_err(|error| format!("Could not create folder {path}: {error}"))
    }

    async fn ensure_directory(&self, path: String) -> Result<(), String> {
        let sftp = self
            .sftp
            .as_ref()
            .ok_or_else(|| "SFTP channel is not available".to_owned())?;
        if sftp.try_exists(path.clone()).await.unwrap_or(false) {
            return Ok(());
        }
        match sftp.create_dir(path.clone()).await {
            Ok(()) => Ok(()),
            Err(error) => {
                if sftp.try_exists(path.clone()).await.unwrap_or(false) {
                    Ok(())
                } else {
                    Err(format!("Could not create folder {path}: {error}"))
                }
            }
        }
    }

    async fn rename_entry(&self, old_path: String, new_path: String) -> Result<(), String> {
        let sftp = self
            .sftp
            .as_ref()
            .ok_or_else(|| "SFTP channel is not available".to_owned())?;
        sftp.rename(old_path.clone(), new_path.clone())
            .await
            .map_err(|error| format!("Could not rename {old_path} to {new_path}: {error}"))
    }

    async fn remove_entry(&self, path: String, is_dir: bool) -> Result<(), String> {
        let sftp = self
            .sftp
            .as_ref()
            .ok_or_else(|| "SFTP channel is not available".to_owned())?;
        remove_remote_tree(sftp, path, is_dir).await
    }

    async fn hash_remote(&self, path: &str) -> Result<FileHashes, String> {
        let sftp = self
            .sftp
            .as_ref()
            .ok_or_else(|| "SFTP channel is not available".to_owned())?;
        let mut file = sftp
            .open(path.to_owned())
            .await
            .map_err(|error| format!("Could not read {path}: {error}"))?;
        use md5::{Digest, Md5};
        use sha1::Sha1;
        use sha2::{Sha256, Sha512};
        let mut md5 = Md5::new();
        let mut sha1 = Sha1::new();
        let mut sha256 = Sha256::new();
        let mut sha512 = Sha512::new();
        let mut buffer = vec![0_u8; 64 * 1024];
        loop {
            let read = file
                .read(&mut buffer)
                .await
                .map_err(|error| format!("Could not hash {path}: {error}"))?;
            if read == 0 {
                break;
            }
            let bytes = &buffer[..read];
            md5.update(bytes);
            sha1.update(bytes);
            sha256.update(bytes);
            sha512.update(bytes);
        }
        file.close()
            .await
            .map_err(|error| format!("Could not close {path}: {error}"))?;
        Ok(FileHashes {
            md5: hex_digest(md5.finalize().as_slice()),
            sha1: hex_digest(sha1.finalize().as_slice()),
            sha256: hex_digest(sha256.finalize().as_slice()),
            sha512: hex_digest(sha512.finalize().as_slice()),
        })
    }
}

async fn remove_remote_tree(sftp: &SftpSession, path: String, is_dir: bool) -> Result<(), String> {
    if !is_dir {
        return sftp
            .remove_file(path.clone())
            .await
            .map_err(|error| format!("Could not delete {path}: {error}"));
    }

    let entries = sftp
        .read_dir(path.clone())
        .await
        .map_err(|error| format!("Could not read folder {path}: {error}"))?
        .collect::<Vec<_>>();
    for entry in entries {
        let metadata = entry.metadata();
        let child_is_dir = metadata.is_dir() && !metadata.is_symlink();
        Box::pin(remove_remote_tree(sftp, entry.path(), child_is_dir)).await?;
    }
    sftp.remove_dir(path.clone())
        .await
        .map_err(|error| format!("Could not delete folder {path}: {error}"))
}

fn parent_remote_path(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if let Some((parent, _)) = trimmed.rsplit_once('/') {
        if parent.is_empty() {
            "/".to_owned()
        } else {
            format!("{parent}/")
        }
    } else {
        "/".to_owned()
    }
}

async fn authenticate(
    session: &mut client::Handle<ClientHandler>,
    host: &Host,
    auth: SshAuthMaterial,
) -> Result<(), String> {
    if host.user.trim().is_empty() {
        return Err("Username is required".to_owned());
    }
    let result = match auth {
        SshAuthMaterial::Password(password) => session
            .authenticate_password(host.user.clone(), password)
            .await
            .map_err(|error| format!("Password authentication failed: {error}"))?,
        SshAuthMaterial::PrivateKey(contents) => {
            let key = load_secret_key_from_text(&contents)?;
            let hash = session
                .best_supported_rsa_hash()
                .await
                .map_err(|error| format!("Could not negotiate RSA signature: {error}"))?
                .flatten();
            session
                .authenticate_publickey(
                    host.user.clone(),
                    PrivateKeyWithHashAlg::new(Arc::new(key), hash),
                )
                .await
                .map_err(|error| format!("Public key authentication failed: {error}"))?
        }
        SshAuthMaterial::Agent => authenticate_agent(session, &host.user).await?,
    };
    if result.success() {
        Ok(())
    } else {
        Err(format!("Authentication rejected by {}", host.address()))
    }
}

fn load_secret_key_from_text(contents: &str) -> Result<russh::keys::PrivateKey, String> {
    russh::keys::decode_secret_key(contents, None)
        .map_err(|error| format!("Could not decode private key: {error}"))
}

#[cfg(unix)]
async fn authenticate_agent(
    session: &mut client::Handle<ClientHandler>,
    user: &str,
) -> Result<russh::client::AuthResult, String> {
    use russh::keys::agent::client::AgentClient;
    let mut agent = AgentClient::connect_env()
        .await
        .map_err(|error| format!("Could not connect to SSH agent: {error}"))?;
    authenticate_with_agent(session, user, &mut agent).await
}

#[cfg(windows)]
async fn authenticate_agent(
    session: &mut client::Handle<ClientHandler>,
    user: &str,
) -> Result<russh::client::AuthResult, String> {
    use russh::keys::agent::client::AgentClient;
    let mut agent = AgentClient::connect_named_pipe(r"\\.\pipe\openssh-ssh-agent")
        .await
        .map_err(|error| format!("Could not connect to OpenSSH agent: {error}"))?;
    authenticate_with_agent(session, user, &mut agent).await
}

async fn authenticate_with_agent<S>(
    session: &mut client::Handle<ClientHandler>,
    user: &str,
    agent: &mut russh::keys::agent::client::AgentClient<S>,
) -> Result<russh::client::AuthResult, String>
where
    S: russh::keys::agent::client::AgentStream + Send + Unpin,
{
    use russh::keys::agent::AgentIdentity;
    let identities = agent
        .request_identities()
        .await
        .map_err(|error| format!("Could not list SSH agent identities: {error}"))?;
    if identities.is_empty() {
        return Err("SSH agent has no identities".to_owned());
    }
    let mut last_failure = None;
    for identity in identities {
        let result = match identity {
            AgentIdentity::PublicKey { key, .. } => session
                .authenticate_publickey_with(user.to_owned(), key, None, agent)
                .await
                .map_err(|error| error.to_string()),
            AgentIdentity::Certificate { certificate, .. } => session
                .authenticate_certificate_with(user.to_owned(), certificate, None, agent)
                .await
                .map_err(|error| error.to_string()),
        };
        match result {
            Ok(result) if result.success() => return Ok(result),
            Ok(result) => last_failure = Some(result),
            Err(error) => return Err(error),
        }
    }
    Ok(last_failure.unwrap_or(russh::client::AuthResult::Failure {
        remaining_methods: russh::MethodSet::empty(),
        partial_success: false,
    }))
}

const TRANSFER_ATTEMPTS: u32 = 3;

fn resume_offset(existing_bytes: u64, source_bytes: u64, total_bytes: u64) -> u64 {
    existing_bytes.min(source_bytes).min(total_bytes)
}

#[allow(clippy::too_many_arguments)]
async fn upload_file(
    sftp: Arc<SftpSession>,
    transfer_id: u64,
    local_path: String,
    remote_path: String,
    total_bytes: u64,
    conflict: TransferConflict,
    resume_requested: bool,
    events: Sender<SshEvent>,
    control: &Arc<TransferControl>,
) -> Result<(), String> {
    let Some(remote_path) = resolve_remote_conflict(
        &sftp,
        &remote_path,
        conflict,
        resume_requested,
        transfer_id,
        &events,
    )
    .await
    else {
        return Ok(());
    };
    let local_resolved = local_fs::resolve(&local_path);
    let mut last_error = String::new();
    for attempt in 0..TRANSFER_ATTEMPTS {
        if attempt > 0 {
            let delay = Duration::from_millis(300 * u64::from(attempt));
            tokio::time::sleep(delay).await;
        }
        match upload_attempt(
            &sftp,
            &local_resolved,
            &remote_path,
            transfer_id,
            total_bytes,
            resume_requested || attempt > 0,
            &events,
            control,
        )
        .await
        {
            Ok(()) => {
                let _ = events.send(SshEvent::TransferDone {
                    transfer_id,
                    total_bytes: total_bytes as f64,
                });
                return Ok(());
            }
            Err(error) if error == TRANSFER_CANCELLED => return Err(error),
            Err(error) => last_error = error,
        }
    }
    Err(format!("{last_error} (gave up after {TRANSFER_ATTEMPTS} attempts)"))
}

#[allow(clippy::too_many_arguments)]
async fn upload_attempt(
    sftp: &SftpSession,
    local_path: &std::path::Path,
    remote_path: &str,
    transfer_id: u64,
    total_bytes: u64,
    resume: bool,
    events: &Sender<SshEvent>,
    control: &Arc<TransferControl>,
) -> Result<(), String> {
    let mut local = tokio::fs::File::open(local_path)
        .await
        .map_err(|error| format!("Could not open {}: {error}", local_path.display()))?;
    let local_size = local
        .metadata()
        .await
        .map(|metadata| metadata.len())
        .unwrap_or(total_bytes);
    let mut offset = 0_u64;
    if resume {
        if let Ok(metadata) = sftp.metadata(remote_path).await {
            offset = resume_offset(metadata.size.unwrap_or(0), local_size, total_bytes);
        }
    }
    let mut remote = if offset > 0 {
        sftp.open_with_flags(remote_path, OpenFlags::CREATE | OpenFlags::WRITE)
            .await
            .map_err(|error| format!("Could not open {remote_path}: {error}"))?
    } else {
        sftp.create(remote_path)
            .await
            .map_err(|error| format!("Could not create {remote_path}: {error}"))?
    };
    if offset > 0 {
        local
            .seek(SeekFrom::Start(offset))
            .await
            .map_err(|error| format!("Could not seek {}: {error}", local_path.display()))?;
        remote
            .seek(SeekFrom::Start(offset))
            .await
            .map_err(|error| format!("Could not seek {remote_path}: {error}"))?;
    }
    copy_with_progress(
        &mut local,
        &mut remote,
        transfer_id,
        total_bytes,
        offset,
        events,
        control,
    )
    .await?;
    remote
        .close()
        .await
        .map_err(|error| format!("Could not close {remote_path}: {error}"))?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn download_file(
    sftp: Arc<SftpSession>,
    transfer_id: u64,
    remote_path: String,
    local_path: String,
    total_bytes: u64,
    conflict: TransferConflict,
    resume_requested: bool,
    events: Sender<SshEvent>,
    control: &Arc<TransferControl>,
) -> Result<(), String> {
    let resolved = local_fs::resolve(&local_path);
    if let Some(parent) = resolved.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
    }
    let Some(destination) = resolve_local_conflict(
        &resolved,
        conflict,
        resume_requested,
        transfer_id,
        &events,
    )
    .await
    else {
        return Ok(());
    };
    let mut last_error = String::new();
    for attempt in 0..TRANSFER_ATTEMPTS {
        if attempt > 0 {
            let delay = Duration::from_millis(300 * u64::from(attempt));
            tokio::time::sleep(delay).await;
        }
        match download_attempt(
            &sftp,
            &remote_path,
            &destination,
            transfer_id,
            total_bytes,
            resume_requested || attempt > 0,
            &events,
            control,
        )
        .await
        {
            Ok(()) => {
                let _ = events.send(SshEvent::TransferDone {
                    transfer_id,
                    total_bytes: total_bytes as f64,
                });
                return Ok(());
            }
            Err(error) if error == TRANSFER_CANCELLED => return Err(error),
            Err(error) => last_error = error,
        }
    }
    Err(format!("{last_error} (gave up after {TRANSFER_ATTEMPTS} attempts)"))
}

#[allow(clippy::too_many_arguments)]
async fn download_attempt(
    sftp: &SftpSession,
    remote_path: &str,
    local_path: &std::path::Path,
    transfer_id: u64,
    total_bytes: u64,
    resume: bool,
    events: &Sender<SshEvent>,
    control: &Arc<TransferControl>,
) -> Result<(), String> {
    let mut remote = sftp
        .open(remote_path)
        .await
        .map_err(|error| format!("Could not open {remote_path}: {error}"))?;
    let mut offset = 0_u64;
    if resume {
        let local_size = tokio::fs::metadata(local_path)
            .await
            .map(|metadata| metadata.len())
            .unwrap_or(0);
        let remote_size = remote
            .metadata()
            .await
            .ok()
            .and_then(|metadata| metadata.size)
            .unwrap_or(0);
        offset = resume_offset(local_size, remote_size, total_bytes);
    }
    let mut local = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .open(local_path)
        .await
        .map_err(|error| format!("Could not create {}: {error}", local_path.display()))?;
    local
        .set_len(offset)
        .await
        .map_err(|error| format!("Could not truncate {}: {error}", local_path.display()))?;
    if offset > 0 {
        local
            .seek(SeekFrom::Start(offset))
            .await
            .map_err(|error| format!("Could not seek {}: {error}", local_path.display()))?;
        remote
            .seek(SeekFrom::Start(offset))
            .await
            .map_err(|error| format!("Could not seek {remote_path}: {error}"))?;
    }
    copy_with_progress(
        &mut remote,
        &mut local,
        transfer_id,
        total_bytes,
        offset,
        events,
        control,
    )
    .await?;
    local
        .flush()
        .await
        .map_err(|error| format!("Could not flush {}: {error}", local_path.display()))?;
    Ok(())
}

async fn resolve_remote_conflict(
    sftp: &SftpSession,
    path: &str,
    conflict: TransferConflict,
    resume: bool,
    transfer_id: u64,
    events: &Sender<SshEvent>,
) -> Option<String> {
    if sftp.metadata(path).await.is_err() {
        return Some(path.to_owned());
    }
    if resume {
        return Some(path.to_owned());
    }
    match conflict {
        TransferConflict::Overwrite => Some(path.to_owned()),
        TransferConflict::Skip => {
            let _ = events.send(SshEvent::TransferSkipped {
                transfer_id,
                message: format!("Skipped existing remote file {path}"),
            });
            None
        }
        TransferConflict::Rename => {
            for index in 1..1000 {
                let candidate = renamed_remote_path(path, index);
                if sftp.metadata(&candidate).await.is_err() {
                    let _ = events.send(SshEvent::TransferRenamed {
                        transfer_id,
                        destination: candidate.clone(),
                    });
                    return Some(candidate);
                }
            }
            let _ = events.send(SshEvent::TransferFailed {
                transfer_id,
                message: format!("Could not find a free remote name for {path}"),
            });
            None
        }
    }
}

async fn resolve_local_conflict(
    path: &std::path::Path,
    conflict: TransferConflict,
    resume: bool,
    transfer_id: u64,
    events: &Sender<SshEvent>,
) -> Option<std::path::PathBuf> {
    if tokio::fs::metadata(path).await.is_err() {
        return Some(path.to_path_buf());
    }
    if resume {
        return Some(path.to_path_buf());
    }
    match conflict {
        TransferConflict::Overwrite => Some(path.to_path_buf()),
        TransferConflict::Skip => {
            let _ = events.send(SshEvent::TransferSkipped {
                transfer_id,
                message: format!("Skipped existing local file {}", path.display()),
            });
            None
        }
        TransferConflict::Rename => {
            for index in 1..1000 {
                let candidate = renamed_local_path(path, index);
                if tokio::fs::metadata(&candidate).await.is_err() {
                    let _ = events.send(SshEvent::TransferRenamed {
                        transfer_id,
                        destination: candidate.display().to_string(),
                    });
                    return Some(candidate);
                }
            }
            let _ = events.send(SshEvent::TransferFailed {
                transfer_id,
                message: format!("Could not find a free local name for {}", path.display()),
            });
            None
        }
    }
}

fn renamed_remote_path(path: &str, index: u32) -> String {
    let (directory, name) = match path.rfind('/') {
        Some(position) => (&path[..=position], &path[position + 1..]),
        None => ("", path),
    };
    let (stem, extension) = match name.rfind('.') {
        Some(position) if position > 0 => (&name[..position], &name[position..]),
        _ => (name, ""),
    };
    format!("{directory}{stem} ({index}){extension}")
}

fn renamed_local_path(path: &std::path::Path, index: u32) -> std::path::PathBuf {
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("file");
    let name = match path.extension().and_then(|extension| extension.to_str()) {
        Some(extension) => format!("{stem} ({index}).{extension}"),
        None => format!("{stem} ({index})"),
    };
    path.with_file_name(name)
}

#[allow(clippy::too_many_arguments)]
async fn copy_between_remote(
    source: Arc<SftpSession>,
    destination: Arc<SftpSession>,
    transfer_id: u64,
    source_path: String,
    destination_path: String,
    total_bytes: u64,
    conflict: TransferConflict,
    resume_requested: bool,
    events: Sender<SshEvent>,
    control: &Arc<TransferControl>,
) -> Result<(), String> {
    let Some(destination_path) = resolve_remote_conflict(
        &destination,
        &destination_path,
        conflict,
        resume_requested,
        transfer_id,
        &events,
    )
    .await
    else {
        return Ok(());
    };
    let mut last_error = String::new();
    for attempt in 0..TRANSFER_ATTEMPTS {
        if attempt > 0 {
            let delay = Duration::from_millis(300 * u64::from(attempt));
            tokio::time::sleep(delay).await;
        }
        match copy_remote_attempt(
            &source,
            &destination,
            &source_path,
            &destination_path,
            transfer_id,
            total_bytes,
            resume_requested || attempt > 0,
            &events,
            control,
        )
        .await
        {
            Ok(()) => {
                let _ = events.send(SshEvent::TransferDone {
                    transfer_id,
                    total_bytes: total_bytes as f64,
                });
                return Ok(());
            }
            Err(error) if error == TRANSFER_CANCELLED => return Err(error),
            Err(error) => last_error = error,
        }
    }
    Err(format!("{last_error} (gave up after {TRANSFER_ATTEMPTS} attempts)"))
}

#[allow(clippy::too_many_arguments)]
async fn copy_remote_attempt(
    source: &SftpSession,
    destination: &SftpSession,
    source_path: &str,
    destination_path: &str,
    transfer_id: u64,
    total_bytes: u64,
    resume: bool,
    events: &Sender<SshEvent>,
    control: &Arc<TransferControl>,
) -> Result<(), String> {
    let mut source_file = source
        .open(source_path)
        .await
        .map_err(|error| format!("Could not open {source_path}: {error}"))?;
    let mut offset = 0_u64;
    if resume {
        if let Ok(metadata) = destination.metadata(destination_path).await {
            let destination_size = metadata.size.unwrap_or(0);
            let source_size = source_file
                .metadata()
                .await
                .ok()
                .and_then(|metadata| metadata.size)
                .unwrap_or(0);
            offset = resume_offset(destination_size, source_size, total_bytes);
        }
    }
    let mut destination_file = if offset > 0 {
        destination
            .open_with_flags(destination_path, OpenFlags::CREATE | OpenFlags::WRITE)
            .await
            .map_err(|error| format!("Could not open {destination_path}: {error}"))?
    } else {
        destination
            .create(destination_path)
            .await
            .map_err(|error| format!("Could not create {destination_path}: {error}"))?
    };
    if offset > 0 {
        source_file
            .seek(SeekFrom::Start(offset))
            .await
            .map_err(|error| format!("Could not seek {source_path}: {error}"))?;
        destination_file
            .seek(SeekFrom::Start(offset))
            .await
            .map_err(|error| format!("Could not seek {destination_path}: {error}"))?;
    }
    copy_with_progress(
        &mut source_file,
        &mut destination_file,
        transfer_id,
        total_bytes,
        offset,
        events,
        control,
    )
    .await?;
    destination_file
        .close()
        .await
        .map_err(|error| format!("Could not close {destination_path}: {error}"))?;
    Ok(())
}

async fn stage_remote_files_for_clipboard(
    sftp: Arc<SftpSession>,
    remote_paths: &[String],
) -> Result<Vec<PathBuf>, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    let root = std::env::temp_dir()
        .join("rshell-clipboard")
        .join(format!("{}-{stamp}", std::process::id()));
    tokio::fs::create_dir_all(&root)
        .await
        .map_err(|error| format!("Could not create clipboard staging directory: {error}"))?;

    let result = async {
        let mut staged = Vec::new();
        for remote_path in remote_paths {
            let remote_path = remote_path.trim_end_matches('/');
            let Some(name) = remote_path
                .rsplit('/')
                .next()
                .filter(|name| !name.is_empty())
            else {
                return Err("Cannot copy the remote root directory".to_owned());
            };
            let local_path = unique_staging_path(
                &root,
                &staging_file_name(name),
                is_windows_reserved_name(name),
            );
            let metadata = sftp
                .metadata(remote_path.to_owned())
                .await
                .map_err(|error| format!("Could not inspect {remote_path}: {error}"))?;
            stage_remote_entry(
                &sftp,
                remote_path,
                &local_path,
                metadata.is_dir(),
                metadata.is_regular(),
            )
            .await?;
            staged.push(local_path);
        }
        if staged.is_empty() {
            return Err("No remote files were selected".to_owned());
        }
        Ok(staged)
    }
    .await;
    if result.is_err() {
        let _ = tokio::fs::remove_dir_all(&root).await;
    }
    result
}

fn stage_remote_entry<'a>(
    sftp: &'a SftpSession,
    remote_path: &'a str,
    local_path: &'a std::path::Path,
    is_dir: bool,
    is_file: bool,
) -> Pin<Box<dyn Future<Output = Result<(), String>> + 'a>> {
    Box::pin(async move {
        if is_dir {
            tokio::fs::create_dir_all(local_path)
                .await
                .map_err(|error| format!("Could not create {}: {error}", local_path.display()))?;
            let entries = sftp
                .read_dir(remote_path.to_owned())
                .await
                .map_err(|error| {
                    format!("Could not read remote directory {remote_path}: {error}")
                })?;
            let mut entries = entries.collect::<Vec<_>>();
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                let file_type = entry.file_type();
                if file_type.is_symlink() || !(file_type.is_dir() || file_type.is_file()) {
                    continue;
                }
                let name = entry.file_name();
                let local_child = unique_staging_path(
                    local_path,
                    &staging_file_name(&name),
                    is_windows_reserved_name(&name),
                );
                stage_remote_entry(
                    sftp,
                    &entry.path(),
                    &local_child,
                    file_type.is_dir(),
                    file_type.is_file(),
                )
                .await?;
            }
            return Ok(());
        }
        if !is_file {
            return Err(format!("{remote_path} is not a regular file or directory"));
        }
        let mut remote = sftp
            .open(remote_path.to_owned())
            .await
            .map_err(|error| format!("Could not open {remote_path}: {error}"))?;
        if let Some(parent) = local_path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
        }
        let mut local = tokio::fs::File::create(local_path)
            .await
            .map_err(|error| format!("Could not create {}: {error}", local_path.display()))?;
        tokio::io::copy(&mut remote, &mut local)
            .await
            .map_err(|error| format!("Could not copy {remote_path}: {error}"))?;
        local
            .flush()
            .await
            .map_err(|error| format!("Could not flush {}: {error}", local_path.display()))?;
        let _ = remote.close().await;
        Ok(())
    })
}

fn unique_staging_path(root: &std::path::Path, name: &str, reserved: bool) -> PathBuf {
    let name = if reserved {
        format!("_{name}")
    } else {
        name.to_owned()
    };
    let mut candidate = root.join(&name);
    if !candidate.exists() {
        return candidate;
    }
    let path = std::path::Path::new(&name);
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("file");
    let extension = path.extension().and_then(|extension| extension.to_str());
    for index in 1_u32.. {
        candidate = match extension {
            Some(extension) => root.join(format!("{stem} ({index}).{extension}")),
            None => root.join(format!("{stem} ({index})")),
        };
        if !candidate.exists() {
            return candidate;
        }
    }
    unreachable!("the u32 staging suffix space is finite")
}

fn staging_file_name(name: &str) -> String {
    #[cfg(windows)]
    {
        let mut sanitized = name
            .chars()
            .map(|character| {
                if character.is_control()
                    || matches!(
                        character,
                        '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
                    )
                {
                    '_'
                } else {
                    character
                }
            })
            .collect::<String>();
        sanitized = sanitized.trim_end_matches([' ', '.']).to_owned();
        if sanitized.is_empty() {
            sanitized.push('_');
        }
        sanitized
    }
    #[cfg(not(windows))]
    {
        name.to_owned()
    }
}

fn is_windows_reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|number| number.len() == 1 && matches!(number.as_bytes()[0], b'1'..=b'9'))
}

async fn copy_with_progress<R, W>(
    reader: &mut R,
    writer: &mut W,
    transfer_id: u64,
    total_bytes: u64,
    offset: u64,
    events: &Sender<SshEvent>,
    control: &Arc<TransferControl>,
) -> Result<(), String>
where
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut transferred = offset;
    let resumed = offset;
    let started = Instant::now();
    let mut last_report = Instant::now();
    loop {
        control.wait_until_runnable().await?;
        let read = reader
            .read(&mut buffer)
            .await
            .map_err(|error| format!("Transfer read failed: {error}"))?;
        if read == 0 {
            break;
        }
        writer
            .write_all(&buffer[..read])
            .await
            .map_err(|error| format!("Transfer write failed: {error}"))?;
        transferred += read as u64;
        if last_report.elapsed() >= Duration::from_millis(120) {
            last_report = Instant::now();
            let elapsed = started.elapsed().as_secs_f64().max(0.001);
            let _ = events.send(SshEvent::TransferProgress {
                transfer_id,
                transferred_bytes: transferred as f64,
                total_bytes: total_bytes.max(transferred) as f64,
                speed_bps: (transferred - resumed) as f64 / elapsed,
            });
        }
    }
    let _ = events.send(SshEvent::TransferProgress {
        transfer_id,
        transferred_bytes: transferred as f64,
        total_bytes: total_bytes.max(transferred) as f64,
        speed_bps: 0.0,
    });
    Ok(())
}

fn remote_entry(entry: russh_sftp::client::fs::DirEntry) -> FileEntry {
    let name = entry.file_name();
    let metadata = entry.metadata();
    let permissions = metadata.permissions();
    let type_prefix = if metadata.is_dir() {
        'd'
    } else if metadata.is_symlink() {
        'l'
    } else {
        '-'
    };
    let owner = match (&metadata.user, &metadata.group) {
        (Some(user), Some(group)) => format!("{user}:{group}"),
        (Some(user), None) => user.clone(),
        (None, Some(group)) => (metadata.uid, Some(group.clone()))
            .0
            .map(|uid| format!("{uid}:{group}"))
            .unwrap_or_else(|| format!(":{}", group)),
        (None, None) => match (metadata.uid, metadata.gid) {
            (Some(uid), Some(gid)) => format!("{uid}:{gid}"),
            (Some(uid), None) => uid.to_string(),
            _ => "-".to_owned(),
        },
    };
    FileEntry {
        archive: is_archive(&name),
        name,
        is_dir: metadata.is_dir(),
        size: metadata.len(),
        modified: metadata
            .modified()
            .ok()
            .map(local_fs::modified_label)
            .unwrap_or_else(|| "--".to_owned()),
        perm: format!("{type_prefix}{permissions}"),
        owner,
        symlink: metadata.is_symlink(),
    }
}

fn is_archive(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".zip", ".tar", ".gz", ".tgz", ".bz2", ".xz", ".7z", ".rar"]
        .iter()
        .any(|extension| lower.ends_with(extension))
}

pub fn md5_bytes(bytes: &[u8]) -> String {
    use md5::{Digest, Md5};
    let digest = Md5::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn hash_local(path: &str) -> Result<FileHashes, String> {
    let resolved = local_fs::resolve(path);
    let mut file = std::fs::File::open(&resolved)
        .map_err(|error| format!("Could not read {}: {error}", resolved.display()))?;
    use md5::{Digest, Md5};
    use sha1::Sha1;
    use sha2::{Sha256, Sha512};
    use std::io::Read;
    let mut md5 = Md5::new();
    let mut sha1 = Sha1::new();
    let mut sha256 = Sha256::new();
    let mut sha512 = Sha512::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("Could not hash {}: {error}", resolved.display()))?;
        if read == 0 {
            break;
        }
        let bytes = &buffer[..read];
        md5.update(bytes);
        sha1.update(bytes);
        sha256.update(bytes);
        sha512.update(bytes);
    }
    Ok(FileHashes {
        md5: hex_digest(md5.finalize().as_slice()),
        sha1: hex_digest(sha1.finalize().as_slice()),
        sha256: hex_digest(sha256.finalize().as_slice()),
        sha512: hex_digest(sha512.finalize().as_slice()),
    })
}

fn hex_digest(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl Drop for SshManager {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn host_key_name(host: &Host) -> String {
    format!("{}:{}", host.ip, host.port)
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;
    use std::sync::Arc;
    use std::time::Duration;

    use russh::server::{self, Msg, Session as ServerSession};
    use russh::{Channel, ChannelId};

    use super::*;
    use crate::domain::{AuthKind, ConnectionBackend, HostStatus, KeySource};

    #[test]
    fn conflict_rename_appends_a_suffix_before_the_extension() {
        assert_eq!(
            renamed_remote_path("/srv/app.tar.gz", 1),
            "/srv/app.tar (1).gz"
        );
        assert_eq!(renamed_remote_path("/srv/README", 2), "/srv/README (2)");
        assert_eq!(renamed_remote_path("notes.txt", 1), "notes (1).txt");
        assert_eq!(
            renamed_local_path(std::path::Path::new("/tmp/report.pdf"), 3),
            std::path::PathBuf::from("/tmp/report (3).pdf")
        );
    }

    #[test]
    fn resume_offset_never_exceeds_the_source_or_expected_size() {
        assert_eq!(resume_offset(512, 1024, 1024), 512);
        assert_eq!(resume_offset(2048, 1024, 1024), 1024);
        assert_eq!(resume_offset(900, 1200, 1000), 900);
    }

    #[derive(Clone, Default)]
    struct EchoServer {
        session_channels: Arc<std::sync::Mutex<std::collections::HashSet<ChannelId>>>,
    }

    impl server::Handler for EchoServer {
        type Error = russh::Error;

        async fn auth_password(
            &mut self,
            _user: &str,
            _password: &str,
        ) -> Result<server::Auth, Self::Error> {
            Ok(server::Auth::Accept)
        }

        async fn channel_open_session(
            &mut self,
            channel: Channel<Msg>,
            reply: server::ChannelOpenHandle,
            _session: &mut ServerSession,
        ) -> Result<(), Self::Error> {
            if let Ok(mut channels) = self.session_channels.lock() {
                channels.insert(channel.id());
            }
            reply.accept().await;
            Ok(())
        }

        async fn pty_request(
            &mut self,
            channel: ChannelId,
            _term: &str,
            _col_width: u32,
            _row_height: u32,
            _pix_width: u32,
            _pix_height: u32,
            _modes: &[(russh::Pty, u32)],
            session: &mut ServerSession,
        ) -> Result<(), Self::Error> {
            let _ = session.channel_success(channel);
            Ok(())
        }

        async fn shell_request(
            &mut self,
            channel: ChannelId,
            session: &mut ServerSession,
        ) -> Result<(), Self::Error> {
            let _ = session.channel_success(channel);
            session.data(channel, b"welcome to rshell test\r\n".to_vec())?;
            Ok(())
        }

        async fn data(
            &mut self,
            channel: ChannelId,
            data: &[u8],
            session: &mut ServerSession,
        ) -> Result<(), Self::Error> {
            let is_session_channel = self
                .session_channels
                .lock()
                .map(|channels| channels.contains(&channel))
                .unwrap_or(false);
            if is_session_channel {
                session.data(channel, data.to_vec())?;
            }
            Ok(())
        }

        async fn channel_open_direct_tcpip(
            &mut self,
            channel: Channel<Msg>,
            host_to_connect: &str,
            port_to_connect: u32,
            _originator_address: &str,
            _originator_port: u32,
            reply: server::ChannelOpenHandle,
            _session: &mut ServerSession,
        ) -> Result<(), Self::Error> {
            reply.accept().await;
            let host = host_to_connect.to_owned();
            tokio::spawn(async move {
                let Ok(mut stream) =
                    tokio::net::TcpStream::connect((host.as_str(), port_to_connect as u16)).await
                else {
                    return;
                };
                let mut channel = channel.into_stream();
                let _ = tokio::io::copy_bidirectional(&mut stream, &mut channel).await;
            });
            Ok(())
        }
    }

    #[derive(Clone, Default)]
    struct BastionServer {
        lines: Arc<std::sync::Mutex<Vec<String>>>,
        buffers: Arc<std::sync::Mutex<HashMap<ChannelId, Vec<u8>>>>,
        stages: Arc<std::sync::Mutex<HashMap<ChannelId, u8>>>,
    }

    impl BastionServer {
        fn prompt(session: &mut ServerSession, channel: ChannelId, text: &str) {
            let mut data = b"\x1b[2J\x1b[H".to_vec();
            data.extend_from_slice(text.as_bytes());
            let _ = session.data(channel, data);
        }

        fn stage(&self, channel: ChannelId) -> u8 {
            self.stages
                .lock()
                .map(|stages| stages.get(&channel).copied().unwrap_or(0))
                .unwrap_or(0)
        }

        fn set_stage(&self, channel: ChannelId, stage: u8) {
            if let Ok(mut stages) = self.stages.lock() {
                stages.insert(channel, stage);
            }
        }
    }

    impl server::Handler for BastionServer {
        type Error = russh::Error;

        async fn auth_password(
            &mut self,
            _user: &str,
            _password: &str,
        ) -> Result<server::Auth, Self::Error> {
            Ok(server::Auth::Accept)
        }

        async fn channel_open_session(
            &mut self,
            channel: Channel<Msg>,
            reply: server::ChannelOpenHandle,
            _session: &mut ServerSession,
        ) -> Result<(), Self::Error> {
            reply.accept().await;
            self.set_stage(channel.id(), 0);
            Ok(())
        }

        async fn pty_request(
            &mut self,
            channel: ChannelId,
            _term: &str,
            _col_width: u32,
            _row_height: u32,
            _pix_width: u32,
            _pix_height: u32,
            _modes: &[(russh::Pty, u32)],
            session: &mut ServerSession,
        ) -> Result<(), Self::Error> {
            let _ = session.channel_success(channel);
            Ok(())
        }

        async fn shell_request(
            &mut self,
            channel: ChannelId,
            session: &mut ServerSession,
        ) -> Result<(), Self::Error> {
            let _ = session.channel_success(channel);
            Self::prompt(session, channel, "请选择资产: ");
            Ok(())
        }

        async fn data(
            &mut self,
            channel: ChannelId,
            data: &[u8],
            session: &mut ServerSession,
        ) -> Result<(), Self::Error> {
            let Ok(mut buffers) = self.buffers.lock() else {
                return Ok(());
            };
            let buffer = buffers.entry(channel).or_default();
            buffer.extend_from_slice(data);
            while let Some(position) = buffer
                .iter()
                .position(|byte| *byte == b'\r' || *byte == b'\n')
            {
                let line = buffer.drain(..=position).collect::<Vec<_>>();
                let line = String::from_utf8_lossy(&line).trim().to_owned();
                if line.is_empty() {
                    continue;
                }
                if let Ok(mut lines) = self.lines.lock() {
                    lines.push(line.clone());
                }
                let stage = self.stage(channel);
                match stage {
                    0 => {
                        self.set_stage(channel, 1);
                        Self::prompt(session, channel, "用户名: ");
                    }
                    1 => {
                        self.set_stage(channel, 2);
                        Self::prompt(session, channel, "密码: ");
                    }
                    2 => {
                        self.set_stage(channel, 3);
                        if line == "target-pass" {
                            Self::prompt(session, channel, "root@host:~# ");
                        } else {
                            Self::prompt(session, channel, "密码错误\r\n");
                        }
                    }
                    _ => {}
                }
            }
            Ok(())
        }
    }

    #[tokio::test]
    async fn bastion_auto_login_sends_credentials_and_becomes_ready() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let config = rudimentary_server_config();
        let server = BastionServer::default();
        let lines = server.lines.clone();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let _ = server::run_stream(config, stream, server).await;
        });

        let mut bastion = test_host(addr);
        bastion.id = 10;
        bastion.bastion_kind = BastionKind::Sangfor;
        let mut target = test_host(addr);
        target.id = 11;
        target.ip = "192.0.2.10".to_owned();
        target.port = 22;
        let plan = SessionPlan {
            target,
            transport: bastion,
            bastion: Some(BastionContext {
                asset_selector: "asset-42".to_owned(),
                target_user: "ops".to_owned(),
                target_password: "target-pass".to_owned(),
                ready_pattern: None,
            }),
        };

        let mut manager = SshManager::new(HashMap::new());
        manager
            .open_terminal(
                1,
                plan,
                SshAuthMaterial::Password("secret".to_owned()),
                None,
                80,
                24,
            )
            .unwrap();

        let mut ready = false;
        let mut phases = Vec::new();
        let mut output = Vec::new();
        for _ in 0..240 {
            tokio::time::sleep(Duration::from_millis(25)).await;
            for event in manager.drain_events() {
                match event {
                    SshEvent::BastionState {
                        phase,
                        paused,
                        reason,
                        ..
                    } => {
                        assert!(!paused, "bastion paused: {reason:?}");
                        phases.push(phase);
                    }
                    SshEvent::SessionReady { host_id, .. } => {
                        assert_eq!(host_id, 11);
                        ready = true;
                    }
                    SshEvent::TerminalData { data, .. } => output.extend(data),
                    SshEvent::ConnectFailed { message, .. } => panic!("{message}"),
                    _ => {}
                }
            }
            if ready {
                break;
            }
        }
        assert!(ready, "bastion session never became ready");
        assert!(phases.contains(&BastionPhase::WaitingForUsername));
        assert!(phases.contains(&BastionPhase::WaitingForPassword));
        assert!(phases.contains(&BastionPhase::WaitingForShell));
        let output_text = String::from_utf8_lossy(&output);
        assert!(output_text.contains("请选择资产"));
        assert!(output_text.contains("root@host"));
        let lines = lines.lock().unwrap().clone();
        assert_eq!(lines, vec!["asset-42", "ops", "target-pass"]);
        manager.close_tab(1);
    }

    #[tokio::test]
    async fn bastion_wrong_password_pauses_without_retry() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let config = rudimentary_server_config();
        let server = BastionServer::default();
        let lines = server.lines.clone();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let _ = server::run_stream(config, stream, server).await;
        });

        let mut bastion = test_host(addr);
        bastion.id = 10;
        bastion.bastion_kind = BastionKind::Sangfor;
        let mut target = test_host(addr);
        target.id = 11;
        let plan = SessionPlan {
            target,
            transport: bastion,
            bastion: Some(BastionContext {
                asset_selector: "asset-42".to_owned(),
                target_user: "ops".to_owned(),
                target_password: "wrong-pass".to_owned(),
                ready_pattern: None,
            }),
        };

        let mut manager = SshManager::new(HashMap::new());
        manager
            .open_terminal(
                1,
                plan,
                SshAuthMaterial::Password("secret".to_owned()),
                None,
                80,
                24,
            )
            .unwrap();

        let mut paused = false;
        for _ in 0..160 {
            tokio::time::sleep(Duration::from_millis(25)).await;
            for event in manager.drain_events() {
                match event {
                    SshEvent::BastionState {
                        paused: is_paused,
                        reason,
                        ..
                    } => {
                        if is_paused {
                            assert!(reason.is_some());
                            paused = true;
                        }
                    }
                    SshEvent::SessionReady { .. } => {
                        panic!("wrong password must not become ready");
                    }
                    _ => {}
                }
            }
            if paused {
                break;
            }
        }
        assert!(paused, "wrong password did not pause automatic login");
        tokio::time::sleep(Duration::from_millis(300)).await;
        let lines = lines.lock().unwrap().clone();
        assert_eq!(lines, vec!["asset-42", "ops", "wrong-pass"]);
        manager.close_tab(1);
    }

    #[tokio::test]
    async fn bastion_manual_mode_becomes_ready_immediately() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let config = rudimentary_server_config();
        let server = BastionServer::default();
        let lines = server.lines.clone();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let _ = server::run_stream(config, stream, server).await;
        });

        let mut bastion = test_host(addr);
        bastion.id = 10;
        bastion.bastion_kind = BastionKind::Manual;
        let mut target = test_host(addr);
        target.id = 11;
        let plan = SessionPlan {
            target,
            transport: bastion,
            bastion: Some(BastionContext {
                asset_selector: String::new(),
                target_user: String::new(),
                target_password: String::new(),
                ready_pattern: None,
            }),
        };

        let mut manager = SshManager::new(HashMap::new());
        manager
            .open_terminal(
                1,
                plan,
                SshAuthMaterial::Password("secret".to_owned()),
                None,
                80,
                24,
            )
            .unwrap();

        let mut ready = false;
        let mut manual = false;
        for _ in 0..80 {
            tokio::time::sleep(Duration::from_millis(25)).await;
            for event in manager.drain_events() {
                match event {
                    SshEvent::SessionReady { host_id, .. } => {
                        assert_eq!(host_id, 11);
                        ready = true;
                    }
                    SshEvent::BastionState { phase, .. } => {
                        manual |= phase == BastionPhase::Manual;
                    }
                    SshEvent::ConnectFailed { message, .. } => panic!("{message}"),
                    _ => {}
                }
            }
            if ready {
                break;
            }
        }
        assert!(ready, "manual bastion session never became ready");
        assert!(manual);
        assert!(lines.lock().unwrap().is_empty());
        manager.close_tab(1);
    }

    #[tokio::test]
    async fn terminal_pipeline_connects_and_streams_output() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let config = rudimentary_server_config();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let _ = server::run_stream(config, stream, EchoServer::default()).await;
        });

        let mut manager = SshManager::new(HashMap::new());
        manager
            .open_terminal(
                1,
                direct_plan(test_host(addr)),
                SshAuthMaterial::Password("secret".to_owned()),
                None,
                80,
                24,
            )
            .unwrap();

        let mut connected = false;
        let mut output = Vec::new();
        for _ in 0..80 {
            tokio::time::sleep(Duration::from_millis(25)).await;
            for event in manager.drain_events() {
                match event {
                    SshEvent::Connected { .. } => connected = true,
                    SshEvent::TerminalData { data, .. } => output.extend(data),
                    SshEvent::ConnectFailed { message, .. } => panic!("{message}"),
                    _ => {}
                }
            }
            if connected && String::from_utf8_lossy(&output).contains("welcome") {
                break;
            }
        }
        assert!(connected, "SSH connection did not complete");
        assert!(
            String::from_utf8_lossy(&output).contains("welcome to rshell test"),
            "terminal output was not forwarded"
        );
        manager.close_tab(1);
    }

    #[tokio::test]
    async fn terminal_pipeline_connects_through_jump_host() {
        let target_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target_addr = target_listener.local_addr().unwrap();
        let target_config = rudimentary_server_config();
        tokio::spawn(async move {
            let (stream, _) = target_listener.accept().await.unwrap();
            let _ = server::run_stream(target_config, stream, EchoServer::default()).await;
        });

        let jump_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let jump_addr = jump_listener.local_addr().unwrap();
        let jump_config = rudimentary_server_config();
        tokio::spawn(async move {
            let (stream, _) = jump_listener.accept().await.unwrap();
            let _ = server::run_stream(jump_config, stream, EchoServer::default()).await;
        });

        let mut manager = SshManager::new(HashMap::new());
        manager
            .open_terminal(
                2,
                direct_plan(test_host(target_addr)),
                SshAuthMaterial::Password("secret".to_owned()),
                Some(JumpConnection {
                    host: test_host(jump_addr),
                    auth: SshAuthMaterial::Password("secret".to_owned()),
                }),
                80,
                24,
            )
            .unwrap();

        let mut connected = false;
        let mut output = Vec::new();
        for _ in 0..80 {
            tokio::time::sleep(Duration::from_millis(25)).await;
            for event in manager.drain_events() {
                match event {
                    SshEvent::Connected { .. } => connected = true,
                    SshEvent::TerminalData { data, .. } => output.extend(data),
                    SshEvent::ConnectFailed { message, .. } => panic!("{message}"),
                    _ => {}
                }
            }
            if connected && String::from_utf8_lossy(&output).contains("welcome") {
                break;
            }
        }
        assert!(connected, "jump host SSH connection did not complete");
        assert!(
            String::from_utf8_lossy(&output).contains("welcome to rshell test"),
            "terminal output was not forwarded through the jump host"
        );
        manager.close_tab(2);
    }

    #[derive(Default)]
    struct SftpTestServer {
        clients: Arc<tokio::sync::Mutex<HashMap<ChannelId, Channel<Msg>>>>,
    }

    impl server::Handler for SftpTestServer {
        type Error = russh::Error;

        async fn auth_password(
            &mut self,
            _user: &str,
            _password: &str,
        ) -> Result<server::Auth, Self::Error> {
            Ok(server::Auth::Accept)
        }

        async fn channel_open_session(
            &mut self,
            channel: Channel<Msg>,
            reply: server::ChannelOpenHandle,
            _session: &mut ServerSession,
        ) -> Result<(), Self::Error> {
            self.clients.lock().await.insert(channel.id(), channel);
            reply.accept().await;
            Ok(())
        }

        async fn subsystem_request(
            &mut self,
            channel_id: ChannelId,
            name: &str,
            session: &mut ServerSession,
        ) -> Result<(), Self::Error> {
            if name != "sftp" {
                let _ = session.channel_failure(channel_id);
                return Ok(());
            }
            let Some(channel) = self.clients.lock().await.remove(&channel_id) else {
                let _ = session.channel_failure(channel_id);
                return Ok(());
            };
            let _ = session.channel_success(channel_id);
            russh_sftp::server::run(channel.into_stream(), TestSftpFs::default()).await;
            Ok(())
        }
    }

    #[derive(Default)]
    struct TestSftpFs {
        listed: bool,
    }

    impl russh_sftp::server::Handler for TestSftpFs {
        type Error = russh_sftp::protocol::StatusCode;

        fn unimplemented(&self) -> Self::Error {
            russh_sftp::protocol::StatusCode::OpUnsupported
        }

        async fn init(
            &mut self,
            _version: u32,
            _extensions: HashMap<String, String>,
        ) -> Result<russh_sftp::protocol::Version, Self::Error> {
            Ok(russh_sftp::protocol::Version::new())
        }

        async fn realpath(
            &mut self,
            id: u32,
            _path: String,
        ) -> Result<russh_sftp::protocol::Name, Self::Error> {
            Ok(russh_sftp::protocol::Name {
                id,
                files: vec![russh_sftp::protocol::File::dummy("/")],
            })
        }

        async fn opendir(
            &mut self,
            id: u32,
            path: String,
        ) -> Result<russh_sftp::protocol::Handle, Self::Error> {
            self.listed = false;
            Ok(russh_sftp::protocol::Handle { id, handle: path })
        }

        async fn readdir(
            &mut self,
            id: u32,
            _handle: String,
        ) -> Result<russh_sftp::protocol::Name, Self::Error> {
            if self.listed {
                return Err(russh_sftp::protocol::StatusCode::Eof);
            }
            self.listed = true;
            let mut attrs = FileAttributes::empty();
            attrs.size = Some(12);
            attrs.permissions = Some(0o100644);
            attrs.uid = Some(1000);
            attrs.gid = Some(1000);
            Ok(russh_sftp::protocol::Name {
                id,
                files: vec![russh_sftp::protocol::File::new("hello.txt", attrs)],
            })
        }

        async fn close(
            &mut self,
            id: u32,
            _handle: String,
        ) -> Result<russh_sftp::protocol::Status, Self::Error> {
            Ok(russh_sftp::protocol::Status {
                id,
                status_code: russh_sftp::protocol::StatusCode::Ok,
                error_message: "Ok".to_owned(),
                language_tag: "en-US".to_owned(),
            })
        }
    }

    #[tokio::test]
    async fn sftp_pipeline_lists_remote_directory() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let config = rudimentary_server_config();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let _ = server::run_stream(config, stream, SftpTestServer::default()).await;
        });

        let mut manager = SshManager::new(HashMap::new());
        manager
            .open_sftp(
                2,
                test_host(addr),
                SshAuthMaterial::Password("secret".to_owned()),
                None,
            )
            .unwrap();

        let mut connected = false;
        let mut entries = Vec::new();
        for _ in 0..80 {
            tokio::time::sleep(Duration::from_millis(25)).await;
            for event in manager.drain_events() {
                match event {
                    SshEvent::Connected { .. } => connected = true,
                    SshEvent::RemoteEntries {
                        entries: listed, ..
                    } => entries = listed,
                    SshEvent::ConnectFailed { message, .. }
                    | SshEvent::RemoteError { message, .. } => panic!("{message}"),
                    _ => {}
                }
            }
            if connected && !entries.is_empty() {
                break;
            }
        }
        assert!(connected, "SFTP SSH connection did not complete");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "hello.txt");
        assert_eq!(entries[0].size, 12);
        manager.close_tab(2);
    }

    fn rudimentary_server_config() -> Arc<server::Config> {
        Arc::new(server::Config {
            keys: vec![russh::keys::PrivateKey::random(
                &mut rand::rng(),
                russh::keys::Algorithm::Ed25519,
            )
            .unwrap()],
            ..Default::default()
        })
    }

    #[test]
    fn md5_matches_known_vector() {
        assert_eq!(md5_bytes(b"hello"), "5d41402abc4b2a76b9719d911017c592");
    }

    #[test]
    fn local_hash_check_calculates_md5_and_sha_digests() {
        let path = std::env::temp_dir().join(format!(
            "rshell-hash-{}-{}.txt",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(&path, b"hello").unwrap();
        let hashes = hash_local(&path.display().to_string()).unwrap();
        let _ = std::fs::remove_file(path);
        assert_eq!(hashes.md5, "5d41402abc4b2a76b9719d911017c592");
        assert_eq!(hashes.sha1, "aaf4c61ddcc5e8a2dabede0f3b482cd9aea9434d");
        assert_eq!(
            hashes.sha256,
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
        assert_eq!(
            hashes.sha512,
            "9b71d224bd62f3785d96d46ad3ea3d73319bfbc2890caadae2dff72519673ca72323c3d99ba5c11d7c7acc6e14b8c5da0c4663475c2e5c3adef46f73bcdec043"
        );
    }

    #[test]
    fn remote_parent_paths_keep_a_single_trailing_separator() {
        assert_eq!(parent_remote_path("/var/www/site.conf"), "/var/www/");
        assert_eq!(parent_remote_path("/var/www/folder/"), "/var/www/");
        assert_eq!(parent_remote_path("/top-level"), "/");
    }

    fn direct_plan(host: Host) -> SessionPlan {
        SessionPlan {
            target: host.clone(),
            transport: host,
            bastion: None,
        }
    }

    fn test_host(address: SocketAddr) -> Host {
        Host {
            id: 1,
            folder_id: 1,
            name: "test".to_owned(),
            ip: address.ip().to_string(),
            port: address.port(),
            user: "tester".to_owned(),
            auth: AuthKind::Password,
            key_source: KeySource::FileSystem,
            key_id: None,
            secret: "secret".to_owned(),
            gateway: String::new(),
            jump_host_id: None,
            bastion_kind: crate::domain::BastionKind::Disabled,
            bastion_id: None,
            asset_selector: String::new(),
            ready_pattern: String::new(),
            environment: String::new(),
            note: String::new(),
            startup_command: String::new(),
            env_vars: String::new(),
            color: None,
            keep_alive: 0,
            backend: ConnectionBackend::Ssh,
            os: crate::domain::HostOs::Unknown,
            wsl_distro: None,
            status: HostStatus::Offline,
            latency_ms: None,
            rdp_mode: Default::default(),
            credentials_unavailable: false,
        }
    }
}
