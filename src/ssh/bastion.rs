use crate::domain::BastionKind;

#[derive(Clone, Debug)]
pub struct BastionContext {
    pub asset_selector: String,
    pub target_user: String,
    pub target_password: String,
    pub ready_pattern: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BastionPhase {
    WaitingForAsset,
    WaitingForUsername,
    WaitingForPassword,
    WaitingForShell,
    Ready,
    Paused,
    Manual,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DriverAction {
    Send {
        bytes: Vec<u8>,
        next: BastionPhase,
    },
    Wait,
    Ready,
    Pause {
        phase: BastionPhase,
        reason: String,
    },
    Manual {
        reason: String,
    },
}

pub trait BastionDriver: Send {
    fn kind(&self) -> BastionKind;

    fn next_action(&mut self, screen: &ScreenView<'_>, ctx: &BastionContext) -> DriverAction;

    fn resume(&mut self) -> BastionPhase;

    fn force_pause(&mut self, reason: &str) -> DriverAction;

    fn cancel(&mut self);

    fn phase(&self) -> BastionPhase;
}

pub struct ScreenView<'a> {
    screen: &'a vt100::Screen,
}

impl<'a> ScreenView<'a> {
    pub fn new(screen: &'a vt100::Screen) -> Self {
        Self { screen }
    }

    pub fn tail_lines(&self, count: usize) -> Vec<String> {
        let (_, cols) = self.screen.size();
        let mut lines = self
            .screen
            .rows(0, cols)
            .map(|line| line.trim_end().to_owned())
            .filter(|line| !line.trim().is_empty())
            .collect::<Vec<_>>();
        if lines.len() > count {
            lines.drain(..lines.len() - count);
        }
        lines
    }

    pub fn last_non_empty_line(&self) -> String {
        self.tail_lines(usize::MAX)
            .into_iter()
            .rev()
            .find(|line| !line.trim().is_empty())
            .unwrap_or_default()
    }

    pub fn cursor(&self) -> (u16, u16) {
        self.screen.cursor_position()
    }

    pub fn contains_in_tail(&self, needle: &str, count: usize) -> bool {
        let needle = normalize_text(needle);
        self.tail_lines(count)
            .iter()
            .any(|line| normalize_text(line).contains(&needle))
    }
}

pub fn normalize_text(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

const ASSET_HINTS: &[&str] = &[
    "请选择",
    "选择资产",
    "资产编号",
    "资产列表",
    "请输入资产",
    "select asset",
    "asset id",
    "asset name",
];

const USERNAME_HINTS: &[&str] = &[
    "用户名",
    "账号",
    "登录名",
    "username",
    "login as",
    "login:",
];

const PASSWORD_HINTS: &[&str] = &["密码", "口令", "password"];

const ERROR_HINTS: &[&str] = &[
    "密码错误",
    "认证失败",
    "用户名或密码",
    "无效",
    "锁定",
    "拒绝",
    "权限不足",
    "denied",
    "invalid",
    "failed",
    "locked",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PromptKind {
    Asset,
    Username,
    Password,
}

fn detect_prompt(text: &str) -> Option<PromptKind> {
    if contains_any(text, PASSWORD_HINTS) {
        Some(PromptKind::Password)
    } else if contains_any(text, USERNAME_HINTS) {
        Some(PromptKind::Username)
    } else if contains_any(text, ASSET_HINTS) {
        Some(PromptKind::Asset)
    } else {
        None
    }
}

fn contains_any(text: &str, hints: &[&str]) -> bool {
    hints.iter().any(|hint| text.contains(hint))
}

fn submit(value: &str) -> Vec<u8> {
    let mut bytes = value.trim().as_bytes().to_vec();
    bytes.push(b'\r');
    bytes
}

pub fn driver_for(kind: BastionKind) -> Option<Box<dyn BastionDriver>> {
    match kind {
        BastionKind::Disabled => None,
        BastionKind::Manual | BastionKind::QiAnXin | BastionKind::H3c => {
            Some(Box::new(ManualDriver { kind }))
        }
        BastionKind::Sangfor => Some(Box::new(SangforDriver::new())),
    }
}

struct ManualDriver {
    kind: BastionKind,
}

impl BastionDriver for ManualDriver {
    fn kind(&self) -> BastionKind {
        self.kind
    }

    fn next_action(&mut self, _screen: &ScreenView<'_>, _ctx: &BastionContext) -> DriverAction {
        DriverAction::Manual {
            reason: "Manual bastion mode".to_owned(),
        }
    }

    fn resume(&mut self) -> BastionPhase {
        BastionPhase::Manual
    }

    fn force_pause(&mut self, _reason: &str) -> DriverAction {
        DriverAction::Manual {
            reason: "Manual bastion mode".to_owned(),
        }
    }

    fn cancel(&mut self) {}

    fn phase(&self) -> BastionPhase {
        BastionPhase::Manual
    }
}

pub struct SangforDriver {
    phase: BastionPhase,
    paused_from: Option<BastionPhase>,
    sent_asset: bool,
    sent_username: bool,
    sent_password: bool,
}

impl SangforDriver {
    pub fn new() -> Self {
        Self {
            phase: BastionPhase::WaitingForAsset,
            paused_from: None,
            sent_asset: false,
            sent_username: false,
            sent_password: false,
        }
    }

    fn pause(&mut self, phase: BastionPhase, reason: impl Into<String>) -> DriverAction {
        self.phase = BastionPhase::Paused;
        self.paused_from = Some(phase);
        DriverAction::Pause {
            phase,
            reason: reason.into(),
        }
    }

    fn step_for(&self, prompt: PromptKind) -> Option<BastionPhase> {
        match prompt {
            PromptKind::Asset => Some(BastionPhase::WaitingForAsset),
            PromptKind::Username => Some(BastionPhase::WaitingForUsername),
            PromptKind::Password => Some(BastionPhase::WaitingForPassword),
        }
    }

    fn already_sent(&self, phase: BastionPhase) -> bool {
        match phase {
            BastionPhase::WaitingForAsset => self.sent_asset,
            BastionPhase::WaitingForUsername => self.sent_username,
            BastionPhase::WaitingForPassword => self.sent_password,
            _ => false,
        }
    }
}

impl Default for SangforDriver {
    fn default() -> Self {
        Self::new()
    }
}

impl BastionDriver for SangforDriver {
    fn kind(&self) -> BastionKind {
        BastionKind::Sangfor
    }

    fn next_action(&mut self, screen: &ScreenView<'_>, ctx: &BastionContext) -> DriverAction {
        match self.phase {
            BastionPhase::Ready => return DriverAction::Ready,
            BastionPhase::Manual => {
                return DriverAction::Manual {
                    reason: "Manual bastion mode".to_owned(),
                }
            }
            BastionPhase::Cancelled => return DriverAction::Wait,
            BastionPhase::Paused => {
                return DriverAction::Pause {
                    phase: self.paused_from.unwrap_or(BastionPhase::Paused),
                    reason: "Automatic login is paused".to_owned(),
                }
            }
            _ => {}
        }

        let tail = screen.tail_lines(8);
        let text = normalize_text(&tail.join(" "));
        if contains_any(&text, ERROR_HINTS) {
            let phase = self.phase;
            return self.pause(phase, "Bastion reported an authentication error");
        }

        let prompt = detect_prompt(&text);
        if let Some(step) = prompt.and_then(|prompt| self.step_for(prompt)) {
            if step != self.phase && self.already_sent(step) {
                let current = self.phase;
                return self.pause(
                    current,
                    format!("Screen returned to an earlier step ({})", phase_label(step)),
                );
            }
        }

        match self.phase {
            BastionPhase::WaitingForAsset => {
                if prompt != Some(PromptKind::Asset) {
                    return DriverAction::Wait;
                }
                if ctx.asset_selector.trim().is_empty() {
                    return self.pause(
                        BastionPhase::WaitingForAsset,
                        "Asset selector is empty",
                    );
                }
                self.sent_asset = true;
                self.phase = BastionPhase::WaitingForUsername;
                DriverAction::Send {
                    bytes: submit(&ctx.asset_selector),
                    next: BastionPhase::WaitingForUsername,
                }
            }
            BastionPhase::WaitingForUsername => {
                if prompt != Some(PromptKind::Username) {
                    return DriverAction::Wait;
                }
                if ctx.target_user.trim().is_empty() {
                    return self.pause(
                        BastionPhase::WaitingForUsername,
                        "Target user is empty",
                    );
                }
                self.sent_username = true;
                self.phase = BastionPhase::WaitingForPassword;
                DriverAction::Send {
                    bytes: submit(&ctx.target_user),
                    next: BastionPhase::WaitingForPassword,
                }
            }
            BastionPhase::WaitingForPassword => {
                if prompt != Some(PromptKind::Password) {
                    return DriverAction::Wait;
                }
                if ctx.target_password.is_empty() {
                    return self.pause(
                        BastionPhase::WaitingForPassword,
                        "Target password is empty; enter it manually",
                    );
                }
                self.sent_password = true;
                self.phase = BastionPhase::WaitingForShell;
                DriverAction::Send {
                    bytes: submit(&ctx.target_password),
                    next: BastionPhase::WaitingForShell,
                }
            }
            BastionPhase::WaitingForShell => {
                if prompt.is_some() {
                    return self.pause(
                        BastionPhase::WaitingForShell,
                        "Bastion asked for credentials again",
                    );
                }
                let last = screen.last_non_empty_line();
                if last.trim().is_empty() {
                    return DriverAction::Wait;
                }
                if ready_matches(ctx.ready_pattern.as_deref(), &last) {
                    self.phase = BastionPhase::Ready;
                    DriverAction::Ready
                } else {
                    DriverAction::Wait
                }
            }
            _ => DriverAction::Wait,
        }
    }

    fn resume(&mut self) -> BastionPhase {
        let next = match self.paused_from.take() {
            Some(BastionPhase::WaitingForAsset) => BastionPhase::WaitingForUsername,
            Some(BastionPhase::WaitingForUsername) => BastionPhase::WaitingForPassword,
            Some(BastionPhase::WaitingForPassword) | Some(BastionPhase::WaitingForShell) => {
                BastionPhase::WaitingForShell
            }
            _ => self.phase,
        };
        self.phase = next;
        next
    }

    fn force_pause(&mut self, reason: &str) -> DriverAction {
        let phase = match self.phase {
            BastionPhase::Paused => self.paused_from.unwrap_or(BastionPhase::Paused),
            phase => phase,
        };
        self.pause(phase, reason)
    }

    fn cancel(&mut self) {
        self.phase = BastionPhase::Cancelled;
    }

    fn phase(&self) -> BastionPhase {
        self.phase
    }
}

fn ready_matches(pattern: Option<&str>, line: &str) -> bool {
    if let Some(pattern) = pattern.map(str::trim).filter(|pattern| !pattern.is_empty()) {
        return regex::Regex::new(pattern)
            .map(|regex| regex.is_match(line))
            .unwrap_or(false);
    }
    line.trim_end()
        .chars()
        .last()
        .is_some_and(|character| matches!(character, '#' | '$' | '>'))
}

pub fn phase_label(phase: BastionPhase) -> &'static str {
    match phase {
        BastionPhase::WaitingForAsset => "waiting for asset list",
        BastionPhase::WaitingForUsername => "waiting for target username",
        BastionPhase::WaitingForPassword => "waiting for target password",
        BastionPhase::WaitingForShell => "waiting for target shell",
        BastionPhase::Ready => "ready",
        BastionPhase::Paused => "paused",
        BastionPhase::Manual => "manual",
        BastionPhase::Cancelled => "cancelled",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen_with(lines: &[&str]) -> vt100::Parser {
        let mut parser = vt100::Parser::new(24, 80, 0);
        let mut text = "\r\n".repeat(18);
        text.push_str(&lines.join("\r\n"));
        parser.process(text.as_bytes());
        parser
    }

    fn context() -> BastionContext {
        BastionContext {
            asset_selector: "10.0.0.9".to_owned(),
            target_user: "ops".to_owned(),
            target_password: "secret".to_owned(),
            ready_pattern: None,
        }
    }

    #[test]
    fn follows_assets_username_password_and_shell() {
        let ctx = context();
        let mut driver = SangforDriver::new();

        let asset = screen_with(&["请选择资产:"]);
        let action = driver.next_action(&ScreenView::new(asset.screen()), &ctx);
        assert_eq!(
            action,
            DriverAction::Send {
                bytes: b"10.0.0.9\r".to_vec(),
                next: BastionPhase::WaitingForUsername
            }
        );

        let username = screen_with(&["用户名:"]);
        let action = driver.next_action(&ScreenView::new(username.screen()), &ctx);
        assert_eq!(
            action,
            DriverAction::Send {
                bytes: b"ops\r".to_vec(),
                next: BastionPhase::WaitingForPassword
            }
        );

        let password = screen_with(&["Password:"]);
        let action = driver.next_action(&ScreenView::new(password.screen()), &ctx);
        assert_eq!(
            action,
            DriverAction::Send {
                bytes: b"secret\r".to_vec(),
                next: BastionPhase::WaitingForShell
            }
        );

        let shell = screen_with(&["root@host:~# "]);
        assert_eq!(
            driver.next_action(&ScreenView::new(shell.screen()), &ctx),
            DriverAction::Ready
        );
        assert_eq!(driver.phase(), BastionPhase::Ready);
    }

    #[test]
    fn pauses_on_error_without_retrying() {
        let ctx = context();
        let mut driver = SangforDriver::new();
        let asset = screen_with(&["请选择资产:"]);
        driver.next_action(&ScreenView::new(asset.screen()), &ctx);
        let username = screen_with(&["用户名:"]);
        driver.next_action(&ScreenView::new(username.screen()), &ctx);
        let password = screen_with(&["密码:"]);
        driver.next_action(&ScreenView::new(password.screen()), &ctx);

        let error = screen_with(&["认证失败，密码错误"]);
        match driver.next_action(&ScreenView::new(error.screen()), &ctx) {
            DriverAction::Pause { reason, .. } => assert!(reason.contains("error")),
            action => panic!("expected pause, got {action:?}"),
        }
        let again = screen_with(&["认证失败，密码错误"]);
        assert!(matches!(
            driver.next_action(&ScreenView::new(again.screen()), &ctx),
            DriverAction::Pause { .. }
        ));
    }

    #[test]
    fn empty_password_pauses_and_resume_waits_for_shell() {
        let mut ctx = context();
        ctx.target_password.clear();
        let mut driver = SangforDriver::new();
        let asset = screen_with(&["请选择资产:"]);
        driver.next_action(&ScreenView::new(asset.screen()), &ctx);
        let username = screen_with(&["用户名:"]);
        driver.next_action(&ScreenView::new(username.screen()), &ctx);
        let password = screen_with(&["密码:"]);
        match driver.next_action(&ScreenView::new(password.screen()), &ctx) {
            DriverAction::Pause { phase, .. } => {
                assert_eq!(phase, BastionPhase::WaitingForPassword)
            }
            action => panic!("expected pause, got {action:?}"),
        }
        assert_eq!(driver.resume(), BastionPhase::WaitingForShell);
        let shell = screen_with(&["root@host:~$ "]);
        assert_eq!(
            driver.next_action(&ScreenView::new(shell.screen()), &ctx),
            DriverAction::Ready
        );
    }

    #[test]
    fn pauses_when_screen_falls_back_to_an_earlier_step() {
        let ctx = context();
        let mut driver = SangforDriver::new();
        let asset = screen_with(&["请选择资产:"]);
        driver.next_action(&ScreenView::new(asset.screen()), &ctx);
        let asset_again = screen_with(&["请选择资产:"]);
        assert!(matches!(
            driver.next_action(&ScreenView::new(asset_again.screen()), &ctx),
            DriverAction::Pause { .. }
        ));
    }

    #[test]
    fn custom_ready_pattern_overrides_prompt_characters() {
        let mut ctx = context();
        ctx.ready_pattern = Some(r"^admin@.*\]$".to_owned());
        let mut driver = SangforDriver::new();
        let asset = screen_with(&["请选择资产:"]);
        driver.next_action(&ScreenView::new(asset.screen()), &ctx);
        let username = screen_with(&["用户名:"]);
        driver.next_action(&ScreenView::new(username.screen()), &ctx);
        let password = screen_with(&["密码:"]);
        driver.next_action(&ScreenView::new(password.screen()), &ctx);

        let device = screen_with(&["admin@switch]"]);
        assert_eq!(
            driver.next_action(&ScreenView::new(device.screen()), &ctx),
            DriverAction::Ready
        );
    }

    #[test]
    fn manual_driver_never_sends() {
        let ctx = context();
        let mut driver = driver_for(BastionKind::Manual).unwrap();
        let asset = screen_with(&["请选择资产:"]);
        assert_eq!(
            driver.next_action(&ScreenView::new(asset.screen()), &ctx),
            DriverAction::Manual {
                reason: "Manual bastion mode".to_owned()
            }
        );
    }
}
