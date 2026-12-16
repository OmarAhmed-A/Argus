//! Login sessions from systemd-logind's runtime state.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::sessions::LogonSession;

/// logind state changes on logins only, so listing it every few seconds is plenty.
const REFRESH: Duration = Duration::from_secs(2);
const DIR: &str = "/run/systemd/sessions";

pub(crate) struct SessionLister {
    host: Arc<str>,
    own: Option<u32>,
    at: Option<Instant>,
    list: Vec<LogonSession>,
}

impl SessionLister {
    pub(crate) fn new() -> Self {
        Self {
            host: super::procfs::read_trimmed("/proc/sys/kernel/hostname")
                .unwrap_or_default()
                .into(),
            own: own_session(),
            at: None,
            list: Vec::new(),
        }
    }

    pub(crate) fn list(&mut self) -> Vec<LogonSession> {
        if self.at.is_none_or(|at| at.elapsed() >= REFRESH) {
            self.at = Some(Instant::now());
            self.list.clear();
            let mut buf = Vec::new();
            if let Ok(dir) = std::fs::read_dir(DIR) {
                for entry in dir.flatten() {
                    let Some(id) = entry.file_name().to_str().and_then(|n| n.parse().ok()) else {
                        continue;
                    };
                    let path = entry.path();
                    let Some(text) = path
                        .to_str()
                        .and_then(|p| super::procfs::read_into(p, &mut buf))
                    else {
                        continue;
                    };
                    self.list
                        .extend(parse_session(id, text, &self.host, self.own));
                }
            }
            self.list.sort_by_key(|s| s.id);
        }
        self.list.clone()
    }
}

/// The audit session id of this process, which is the logind session id when
/// the login went through PAM.
pub(crate) fn own_session() -> Option<u32> {
    super::procfs::read_trimmed("/proc/self/sessionid")?
        .parse()
        .ok()
        .filter(|id| *id != u32::MAX)
}

/// A user session of the key-value state file; greeter and lock-screen
/// sessions have no user to list.
fn parse_session(id: u32, text: &str, host: &Arc<str>, own: Option<u32>) -> Option<LogonSession> {
    let (mut user, mut class_user, mut state) = (None, true, "");
    for line in text.lines() {
        match line.split_once('=') {
            Some(("USER", v)) => user = Some(v),
            Some(("CLASS", v)) => class_user = v == "user",
            Some(("STATE", v)) => state = v,
            _ => {}
        }
    }
    let user = user.filter(|u| class_user && !u.is_empty())?;
    if state == "closing" {
        return None;
    }
    Some(LogonSession {
        id,
        user: user.into(),
        domain: host.clone(),
        current: own == Some(id),
        // `online` is signed in without being the foreground session.
        disconnected: state == "online",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_sessions_are_listed_and_greeters_are_not() {
        let host: Arc<str> = "contoso".into();
        let user = "UID=1000\nUSER=alice\nSTATE=active\nCLASS=user\nTYPE=wayland\n";
        let s = parse_session(2, user, &host, Some(2)).unwrap();
        assert_eq!(
            (&*s.user, s.id, s.current, s.disconnected),
            ("alice", 2, true, false)
        );
        let online = user.replace("active", "online");
        assert!(
            parse_session(3, &online, &host, Some(2))
                .unwrap()
                .disconnected
        );
        assert!(parse_session(4, &user.replace("user\n", "greeter\n"), &host, None).is_none());
        assert!(parse_session(5, &user.replace("active", "closing"), &host, None).is_none());
    }
}
