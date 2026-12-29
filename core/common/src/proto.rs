//! Requests the API service may send to the root helper. This list is the whole interface:
//! the helper has no way to run a command supplied by a client.
use crate::manifest::{Installed, Tweak};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Start,
    Stop,
    Restart,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FirewallRule {
    /// `allow` or `deny`.
    pub action: String,
    /// Address or CIDR; empty means anyone.
    #[serde(default)]
    pub source: String,
    /// `tcp`, `udp` or empty for both.
    #[serde(default)]
    pub proto: String,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Forward {
    pub proto: String,
    pub port: u16,
    pub to: String,
    pub to_port: u16,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Firewall {
    #[serde(default)]
    pub rules: Vec<FirewallRule>,
    #[serde(default)]
    pub forwards: Vec<Forward>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Network {
    /// Empty address means DHCP.
    #[serde(default)]
    pub address: String,
    #[serde(default)]
    pub gateway: String,
    #[serde(default)]
    pub dns: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Share {
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub writable: bool,
    #[serde(default)]
    pub smb: bool,
    /// Client network for NFS, such as `192.168.1.0/24`; empty means not shared over NFS.
    #[serde(default)]
    pub nfs: String,
}

/// A drive that is mounted again at every start, always in the same place.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Drive {
    /// Of its file system.
    pub uuid: String,
    /// Name of the folder under `/media`.
    pub dir: String,
    #[serde(default)]
    pub label: String,
}
/// A folder on another computer, mounted at `/media/DIR`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Remote {
    pub dir: String,
    /// `smb`, `nfs` or `sftp`.
    pub kind: String,
    pub host: String,
    /// 0 for the usual one.
    pub port: u16,
    pub folder: String,
    pub user: String,
    pub domain: String,
    /// What the owner confirmed for an SFTP server.
    pub host_key: String,
    pub read_only: bool,
    /// Refuse an SMB connection that others could read.
    pub encrypt: bool,
    /// Also show it inside the media library, where apps can see it.
    pub library: bool,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteState {
    pub on: bool,
    pub error: Option<String>,
    pub space: Option<crate::hw::Space>,
}
/// Apps, and `media` for the library, that live on a remembered drive, with its uuid.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Places(pub BTreeMap<String, String>);
impl Places {
    pub fn of(&self, what: &str) -> Option<&String> {
        self.0.get(what)
    }
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DiskMemory {
    pub on: bool,
    /// `card`, `drive:<uuid>` for a file on a remembered drive, or `partition:<partuuid>` for a whole partition.
    pub place: String,
    /// Size of the file. A partition is always used as a whole.
    pub size_mb: u32,
}

/// The small OLED on pins 3 and 5.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Panel {
    pub on: bool,
    /// `address`, `load`, `storage` and `apps`; empty means all.
    pub pages: Vec<String>,
    /// How long each page stays.
    pub seconds: u32,
    /// Percent.
    pub brightness: u8,
    /// Dark between these hours. The same number twice means never.
    pub night_from: u8,
    pub night_to: u8,
    /// `auto`, `ssd1306` or `sh1106`.
    pub chip: String,
    pub flip: bool,
}
impl Default for Panel {
    fn default() -> Self {
        Panel { on: false, pages: vec![], seconds: 6, brightness: 60, night_from: 0, night_to: 0, chip: "auto".into(), flip: false }
    }
}

/// A host name or path served by Caddy.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Site {
    /// `app.example.com`, or `:8088` for a plain port on the LAN.
    pub host: String,
    #[serde(default)]
    pub path: String,
    /// `port:3000`, `deploy:<name>` or `files:<folder in the media library>`.
    pub target: String,
    /// `public` for a real certificate, `internal` for the local CA, `none` for plain HTTP.
    #[serde(default)]
    pub tls: String,
    /// Only allow private network addresses.
    #[serde(default)]
    pub lan_only: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Deployment {
    pub name: String,
    /// `static`, `node`, `python`, `go`, `php`, `bun` or `deno`.
    pub runtime: String,
    #[serde(default)]
    pub git: String,
    #[serde(default)]
    pub branch: String,
    #[serde(default)]
    pub subdir: String,
    #[serde(default)]
    pub build: String,
    #[serde(default)]
    pub start: String,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    pub port: u16,
    #[serde(default)]
    pub memory_mb: u32,
}

/// One of the owner's own apps: one or more container images that run together.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Own {
    /// Starts with `own-`.
    pub id: String,
    pub name: String,
    pub summary: String,
    /// The port of this machine that has its web page. 0: none.
    pub port: u16,
    pub ports: Vec<crate::manifest::Map>,
    pub parts: Vec<OwnPart>,
    /// For images that are not public.
    pub registry_user: String,
    pub registry_password: String,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OwnPart {
    pub name: String,
    pub image: String,
    /// Replaces the program that the image starts.
    pub command: Vec<String>,
    /// Replaces its arguments.
    pub args: Vec<String>,
    pub workdir: String,
    pub user: String,
    pub memory_mb: u32,
    pub env: BTreeMap<String, String>,
    pub folders: Vec<OwnFolder>,
    pub after: Vec<String>,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OwnFolder {
    /// Name in the app's data, or a folder of the media library (empty: all of it).
    pub name: String,
    pub path: String,
    pub media: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Tuning {
    #[serde(default)]
    pub governor: String,
    /// `HH:MM`, or empty for no scheduled reboot.
    #[serde(default)]
    pub reboot_at: String,
    /// systemd day list such as `Sun` or `Mon,Thu`; empty means every day.
    #[serde(default)]
    pub reboot_days: String,
    /// Keep the log in memory only: less writing to the card, and nothing left after a restart.
    #[serde(default)]
    pub log_in_memory: bool,
    /// Limits in MHz. 0 leaves the value of the kernel.
    #[serde(default)]
    pub cpu_min_mhz: u32,
    #[serde(default)]
    pub cpu_max_mhz: u32,
    #[serde(default)]
    pub gpu_governor: String,
    #[serde(default)]
    pub gpu_max_mhz: u32,
    #[serde(default)]
    pub npu_governor: String,
    #[serde(default)]
    pub npu_max_mhz: u32,
    /// Kernel values, by the names in `KERNEL`.
    #[serde(default)]
    pub kernel: BTreeMap<String, i64>,
}
/// Kernel values the owner can change: name, smallest and largest value.
pub const KERNEL: [(&str, i64, i64); 14] = [
    ("vm.swappiness", 0, 200),
    ("vm.page-cluster", 0, 5),
    ("vm.vfs_cache_pressure", 1, 1000),
    ("vm.dirty_ratio", 1, 90),
    ("vm.dirty_background_ratio", 1, 80),
    ("vm.dirty_expire_centisecs", 100, 60_000),
    ("vm.dirty_writeback_centisecs", 100, 60_000),
    ("vm.min_free_kbytes", 4096, 262_144),
    ("net.core.somaxconn", 128, 65_535),
    ("net.core.rmem_max", 65_536, 67_108_864),
    ("net.core.wmem_max", 65_536, 67_108_864),
    ("net.ipv4.tcp_fastopen", 0, 3),
    ("net.ipv4.tcp_keepalive_time", 60, 86_400),
    ("fs.inotify.max_user_watches", 8192, 4_194_304),
];

/// What the owner can do with sound. Outputs and microphones are named as in `AudioStatus`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum AudioAction {
    Power { on: bool },
    /// Looks for Bluetooth speakers for 15 seconds.
    Scan,
    Pair { mac: String },
    Connect { mac: String },
    Disconnect { mac: String },
    Forget { mac: String },
    Volume { name: String, percent: u32, muted: bool },
    Default { name: String },
    /// One output that plays on all members in step. An existing group with this name is replaced.
    Group { name: String, members: Vec<String> },
    Ungroup { name: String },
    /// Correction for a speaker that is early or late inside a group.
    Delay { name: String, ms: i64 },
    Test { name: String, seconds: u8 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum MailAction {
    Setup { domain: String, host: String },
    /// `address` is the part before the @. Returns a new password.
    Add { address: String, name: String },
    Password { id: String },
    Remove { id: String },
    /// Take over the web server's certificate for the mail name.
    Certificate,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    /// Run the hardware tests in `nuvora-diag` and return their results.
    Diagnose,
    /// Values only root can read: NPU load, SMART data, firewall counters.
    Probe,
    Smart { disk: String },
    Unit { unit: String, action: Action },
    Reboot,
    PowerOff,

    Mount { device: String },
    Unmount { device: String },
    /// Erases a drive. `confirm` must be `erase <device name>`.
    Format { device: String, fs: String, label: String, confirm: String, #[serde(default)] seen: u64 },
    /// `seen` is the size in bytes that the owner saw, so that a swapped drive is noticed. 0 skips the check.
    PartitionCreate { device: String, size_mb: u64, fs: String, label: String, seen: u64 },
    /// `confirm` must be `erase <partition name>`.
    PartitionDelete { device: String, confirm: String, seen: u64 },
    PartitionEnlarge { device: String, seen: u64 },
    /// Mount this drive again at every start.
    DriveKeep { device: String, on: bool },
    /// Move an app, or `media`, to a mounted drive; an empty `device` means back to the card.
    Relocate { what: String, device: String },
    /// Make the data partition fill the card.
    CardGrow,
    /// Graphics cards, and the state of NVIDIA's driver.
    Graphics,
    /// Switch NVIDIA's driver on or off. Its closed parts are downloaded only with `accept`.
    GraphicsDriver { on: bool, #[serde(default)] accept: bool },
    /// Drives that this system can be put on.
    InstallTargets,
    /// Erases a drive and puts this system on it. `confirm` must be `erase <device name>`. `data_mb` 0: all that is left.
    Install { device: String, confirm: String, seen: u64, #[serde(default)] data_mb: u64 },
    /// Without a password the saved one stays.
    RemoteSet { remote: Remote, password: Option<String> },
    RemoteRemove { dir: String },
    RemoteIdentity { host: String, port: u16 },
    PanelSet { panel: Panel },
    DiskMemorySet { memory: DiskMemory, #[serde(default)] confirm: String },
    Shares { shares: Vec<Share>, password: Option<String> },

    /// Applies at once and reverts after 90 seconds unless `NetworkKeep` arrives.
    NetworkSet { network: Network },
    NetworkKeep,
    FirewallSet { firewall: Firewall },
    HostSet { hostname: Option<String>, timezone: Option<String> },
    SshKeys { keys: Option<Vec<String>> },
    TuningSet { tuning: Tuning },
    SitesSet { sites: Vec<Site>, email: String },
    /// The dashboard's certificate, for Caddy.
    DashboardCert { cert: String, key: String },
    /// Last lines of the web server access log.
    RequestLog { lines: u32 },

    AppInstall { id: String, settings: BTreeMap<String, String> },
    /// Make or change one of the owner's own apps and install it.
    OwnSet { app: Own, new: bool },
    /// Ask the registry whether the tag of an own app means a newer image now.
    OwnCheck { id: String },
    AppRemove { id: String, delete_data: bool },
    AppUpdate { id: String },
    AppRollback { id: String },
    AppAction { id: String, action: Action },
    AppEnable { id: String, enabled: bool },
    /// Sign-in in front of the app's page: `off`, `see` or `change`.
    AppGate { id: String, gate: String },
    AppSettings { id: String, settings: BTreeMap<String, String>, auto_update: Option<bool> },
    /// Limits and extra environment of one service of an app.
    AppTweak { id: String, service: String, tweak: Tweak },
    AppLogin { id: String },
    /// Configuration files of an app. Confidential values are replaced by placeholders.
    AppFiles { id: String },
    AppFileRead { id: String, path: String },
    /// `mark` comes from the read, so that a change by the app in between is noticed.
    AppFileWrite { id: String, path: String, text: String, mark: String },
    /// Which part of the chip each app says it uses.
    Engines,
    /// Read-only copy of an app's SQLite database for the browser in the dashboard.
    AppDatabases { id: String },
    AppDatabaseQuery { id: String, path: String, sql: String },
    /// Runs the media stack link step: connects Prowlarr, Radarr, Sonarr and qBittorrent.
    MediaLink,
    /// Connects the Voice app to Home Assistant and makes it the default assistant.
    VoiceLink,
    /// Speaks a text through Home Assistant's voice satellite on this machine.
    Announce { text: String },
    /// Version, health and apps of Home Assistant's Supervisor.
    HomeStatus,
    /// Who answers in Home Assistant: NuvoraOS's agent, or its own built-in assistant.
    HomeAgent { on: bool },
    /// `tools/list` or `tools/call` on the tools that Home Assistant offers to assistants.
    HomeTool { method: String, params: Value },
    /// The state of every entity.
    HomeStates,
    /// Runs one Home Assistant action, such as `light.turn_on`.
    HomeAction { domain: String, service: String, data: Value },
    HomeAutomation { id: String, config: Value },
    /// Whether stored passwords can be read on this board.
    VaultStatus,
    /// The key that opens this card on another board.
    VaultKey,
    VaultRecover { key: String },
    MailStatus,
    Mail { action: MailAction },
    AudioStatus,
    Audio { action: AudioAction },

    BackupRun { id: String, dest: String, keep: u32 },
    BackupList { dest: String },
    /// Installs the app first, with its saved settings, when it is not there.
    BackupRestore { id: String, dest: String, file: String },
    /// Hands a backup to the API service for a download. Returns the path of the copy.
    BackupExport { id: String, dest: String, file: String },
    /// Takes an uploaded backup into the backup folder. Returns its new name.
    BackupImport { id: String, path: String },

    DeploySet { deployment: Deployment, zip: Option<String> },
    DeployRemove { name: String },
    DeployAction { name: String, action: Action },

    UpdateInstall { file: String },
    /// Ask GitHub for the newest release.
    UpdateCheck,
    /// Download and install the newest release.
    UpdateFetch,
    /// Access token for a private repository; empty removes it.
    UpdateToken { token: String },
    UpdateStatus,
    UpdateRollback,

    /// Everybody who has an account in the dashboard, as unprivileged accounts of the system. Whoever
    /// is not in the list loses theirs; the files stay. Answers with the login name of each.
    People { people: Vec<Person> },
    /// The newest checksum of the log of changes, kept where the dashboard cannot change it.
    AuditMark { mark: AuditMark },
    AuditMarks,
    /// Fails with the reason when a line is not an SSH key.
    SshCheck { keys: Vec<String> },
    /// Password for network drives. Empty: no access that way.
    PersonPassword { uid: u32, password: String },
    /// After the account is gone: its private files go to somebody else, or away.
    PersonFiles { uid: u32, to: Option<u32> },
    /// Copies with the rights of that person, so that a link cannot reach further than they can.
    PersonCopy { uid: u32, from: String, to: String },
    /// After the reply, the connection carries a ZIP archive, made with the rights of that person.
    PersonZip { uid: u32, path: String },
    /// After the reply, the connection carries raw terminal bytes. Without a person it is the administrator's.
    Terminal { cols: u16, rows: u16, #[serde(default)] uid: Option<u32> },
}

/// Entry of the log of changes, and the checksum over everything up to it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditMark {
    pub id: i64,
    pub sum: String,
}

/// Numbers for people. Apps and deployments have others.
pub const PEOPLE: std::ops::RangeInclusive<u32> = 3000..=3999;
/// Private files are in `<this>/<number>/files`.
pub fn people_dir() -> std::path::PathBuf {
    std::env::var_os("NUVORA_PEOPLE").map(Into::into).unwrap_or_else(|| "/data/people".into())
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Person {
    pub uid: u32,
    pub name: String,
    /// May use a command line. Without it, SSH only reaches the private files.
    pub shell: bool,
    /// Media library and drives: 0 nothing, 1 see, 2 change.
    pub files: u8,
    pub keys: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    /// Zero or more of these come first. `percent` is absent when unknown.
    Progress { message: String, percent: Option<u8> },
    Ok(Value),
    Err(String),
}

/// Send one request and wait. `progress` sees every progress line.
pub fn call(req: &Request, mut progress: impl FnMut(&str, Option<u8>)) -> Result<Value> {
    let path = crate::helper_socket();
    let mut s = UnixStream::connect(&path).with_context(|| "the system helper is not running")?;
    s.write_all(format!("{}\n", serde_json::to_string(req)?).as_bytes())?;
    for line in BufReader::new(s).lines() {
        match serde_json::from_str(&line?)? {
            Reply::Progress { message, percent } => progress(&message, percent),
            Reply::Ok(v) => return Ok(v),
            Reply::Err(e) => bail!(e),
        }
    }
    bail!("the system helper closed the connection")
}

/// Installed apps, read from the state directory (readable by both services).
pub fn installed(id: &str) -> Option<Installed> {
    let f = crate::state_dir().join("system/apps").join(format!("{id}.json"));
    serde_json::from_slice(&std::fs::read(f).ok()?).ok()
}
