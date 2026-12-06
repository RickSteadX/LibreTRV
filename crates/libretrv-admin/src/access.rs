//! Who may use the admin endpoint, decided from the peer's kernel-reported credentials, and what
//! it may do there ([`Role`]).

use std::fs;
use std::io;

use serde::{Deserialize, Serialize};

use crate::server::Actor;

/// What an endpoint lets the peers it admits do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Every method: the admin socket.
    Admin,
    /// The methods of [`MODERATOR_METHODS`] alone: the moderator socket.
    Moderator,
}

/// What a moderator may do (ours): read an account's record, the reports, the audit log, the
/// trades (running and finished), an account's item and currency flow and where a player is;
/// ban, mute, trade-block, kick and note an account; resolve a report. Granting, server switches,
/// worlds and the address list stay with full admins.
pub const MODERATOR_METHODS: [&str; 22] = [
    "status",
    "admin.role",
    "account.list",
    "account.record",
    "account.sanctions",
    "account.note",
    "account.ban",
    "account.unban",
    "account.mute",
    "account.unmute",
    "account.trade_block",
    "account.trade_unblock",
    "session.kick",
    "reports.list",
    "reports.resolve",
    "player.where",
    "audit.tail",
    "trade.list",
    "trade.history",
    "economy.flow",
    "world.list",
    "server.state",
];

impl Role {
    /// Whether this role may call `method`.
    pub fn allows(self, method: &str) -> bool {
        match self {
            Self::Admin => true,
            Self::Moderator => MODERATOR_METHODS.contains(&method),
        }
    }

    /// Its name, as written.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::Moderator => "moderator",
        }
    }
}

/// Access rule for an admin endpoint: root, the daemon's own uid, and members of its groups (the
/// admin socket's `trvd-admin`; the moderator socket's `trvd-mod`, beside the admin group), each
/// with the policy's [`Role`].
///
/// Membership is checked against the peer's effective gid and, through `/proc/<pid>/status`, its
/// supplementary groups. Access is denied when the supplementary groups cannot be determined: no
/// pid, `/proc` hidden from trvd (`hidepid=`, `ProtectProc=invisible`), or a process whose
/// current ids no longer match the ids it connected with (such as a reused pid).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccessPolicy {
    daemon_uid: u32,
    admin_gid: Option<u32>,
    mod_gid: Option<u32>,
    role: Role,
}

/// Outcome of [`AccessPolicy::check`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Granted: the peer runs as root.
    Root,
    /// Granted: the peer runs as the daemon's own uid.
    DaemonUser,
    /// Granted: the peer's effective gid is the admin group.
    PrimaryGroup,
    /// Granted: the admin group is among the peer's supplementary groups.
    SupplementaryGroup,
    /// Denied: the peer is none of the above.
    Denied,
    /// Denied: group membership could not be determined.
    Undeterminable,
}

impl Access {
    /// Whether the peer may issue requests.
    pub fn is_granted(self) -> bool {
        matches!(
            self,
            Self::Root | Self::DaemonUser | Self::PrimaryGroup | Self::SupplementaryGroup
        )
    }
}

impl AccessPolicy {
    /// A policy for a daemon running as `daemon_uid`, admitting members of `admin_gid` if set,
    /// as admins.
    pub fn new(daemon_uid: u32, admin_gid: Option<u32>) -> Self {
        Self {
            daemon_uid,
            admin_gid,
            mod_gid: None,
            role: Role::Admin,
        }
    }

    /// The moderator socket's policy: the peers [`Self::new`] admits and members of `mod_gid`,
    /// each as a moderator.
    pub fn moderators(daemon_uid: u32, admin_gid: Option<u32>, mod_gid: Option<u32>) -> Self {
        Self {
            daemon_uid,
            admin_gid,
            mod_gid,
            role: Role::Moderator,
        }
    }

    /// What the peers it admits may do.
    pub fn role(&self) -> Role {
        self.role
    }

    /// A policy whose daemon uid is this process's effective uid.
    ///
    /// # Errors
    ///
    /// When `/proc/self/status` cannot be read or parsed.
    pub fn for_current_process(admin_gid: Option<u32>) -> io::Result<Self> {
        Ok(Self::new(current_euid()?, admin_gid))
    }

    /// Decides whether `actor` may use the endpoint.
    pub async fn check(&self, actor: &Actor) -> Access {
        if let Some(access) = self.check_ids(actor) {
            return access;
        }
        if self.admin_gid.is_none() && self.mod_gid.is_none() {
            return Access::Denied;
        }
        let Some(pid) = actor.pid else {
            return Access::Undeterminable;
        };
        match tokio::fs::read_to_string(format!("/proc/{pid}/status")).await {
            Ok(status) => self.check_status(actor, &status),
            Err(_) => Access::Undeterminable,
        }
    }

    /// Whether `gid` is one of the policy's groups.
    fn admits_group(&self, gid: u32) -> bool {
        self.admin_gid == Some(gid) || self.mod_gid == Some(gid)
    }

    /// The decisions that need nothing beyond `SO_PEERCRED`.
    fn check_ids(&self, actor: &Actor) -> Option<Access> {
        if actor.uid == 0 {
            Some(Access::Root)
        } else if actor.uid == self.daemon_uid {
            Some(Access::DaemonUser)
        } else if self.admits_group(actor.gid) {
            Some(Access::PrimaryGroup)
        } else {
            None
        }
    }

    /// Supplementary-group decision from the text of `/proc/<pid>/status`.
    fn check_status(&self, actor: &Actor, status: &str) -> Access {
        let Some(creds) = ProcCreds::parse(status) else {
            return Access::Undeterminable;
        };
        if creds.euid != actor.uid || creds.egid != actor.gid {
            return Access::Undeterminable;
        }
        if creds.groups.iter().any(|gid| self.admits_group(*gid)) {
            Access::SupplementaryGroup
        } else {
            Access::Denied
        }
    }
}

/// Effective uid of this process, from `/proc/self/status`.
///
/// # Errors
///
/// When `/proc/self/status` cannot be read or parsed.
pub fn current_euid() -> io::Result<u32> {
    let status = fs::read_to_string("/proc/self/status")?;
    ProcCreds::parse(&status)
        .map(|creds| creds.euid)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected /proc/self/status format",
            )
        })
}

/// Looks up a group id by name in `/etc/group` (e.g. to resolve `trvd-admin` from config).
///
/// # Errors
///
/// When `/etc/group` cannot be read.
pub fn group_id_by_name(name: &str) -> io::Result<Option<u32>> {
    Ok(find_group(&fs::read_to_string("/etc/group")?, name))
}

fn find_group(group_file: &str, name: &str) -> Option<u32> {
    group_file.lines().find_map(|line| {
        let mut fields = line.split(':');
        if fields.next()? != name {
            return None;
        }
        fields.nth(1)?.trim().parse().ok()
    })
}

/// The ids in a `/proc/<pid>/status` file.
#[derive(Debug, PartialEq, Eq)]
struct ProcCreds {
    euid: u32,
    egid: u32,
    groups: Vec<u32>,
}

impl ProcCreds {
    /// Parses the `Uid:`, `Gid:` and `Groups:` lines; `None` when any is missing or malformed.
    fn parse(status: &str) -> Option<Self> {
        let mut uids = None;
        let mut gids = None;
        let mut groups = None;
        for line in status.lines() {
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            let slot = match key {
                "Uid" => &mut uids,
                "Gid" => &mut gids,
                "Groups" => &mut groups,
                _ => continue,
            };
            *slot = Some(
                value
                    .split_whitespace()
                    .map(|id| id.parse::<u32>().ok())
                    .collect::<Option<Vec<u32>>>()?,
            );
        }
        let (uids, gids) = (uids?, gids?);
        if uids.len() != 4 || gids.len() != 4 {
            return None;
        }
        Some(Self {
            euid: uids[1],
            egid: gids[1],
            groups: groups?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS: &str = "Name:\ttrvctl\nUmask:\t0022\nState:\tS (sleeping)\n\
        Uid:\t1001\t1001\t1001\t1001\nGid:\t1001\t1001\t1001\t1001\nFDSize:\t64\n\
        Groups:\t10 975 1001 \nNStgid:\t4242\n";

    fn actor(uid: u32, gid: u32) -> Actor {
        Actor {
            uid,
            gid,
            pid: Some(4242),
        }
    }

    #[test]
    fn parses_proc_status() {
        assert_eq!(
            ProcCreds::parse(STATUS),
            Some(ProcCreds {
                euid: 1001,
                egid: 1001,
                groups: vec![10, 975, 1001],
            })
        );
        let no_groups = "Uid:\t5\t6\t7\t8\nGid:\t1\t2\t3\t4\nGroups:\t\n";
        assert_eq!(
            ProcCreds::parse(no_groups),
            Some(ProcCreds {
                euid: 6,
                egid: 2,
                groups: vec![],
            })
        );
        assert_eq!(
            ProcCreds::parse("Uid:\t1\t1\t1\t1\nGid:\t1\t1\t1\t1\n"),
            None
        );
        assert_eq!(
            ProcCreds::parse("Uid:\t1\t1\nGid:\t1\t1\t1\t1\nGroups:\n"),
            None
        );
        assert_eq!(
            ProcCreds::parse("Uid:\tx\t1\t1\t1\nGid:\t1\t1\t1\t1\nGroups:\n"),
            None
        );
    }

    #[test]
    fn ids_alone_admit_root_daemon_and_primary_group() {
        let policy = AccessPolicy::new(990, Some(975));
        assert_eq!(policy.check_ids(&actor(0, 0)), Some(Access::Root));
        assert_eq!(policy.check_ids(&actor(990, 990)), Some(Access::DaemonUser));
        assert_eq!(
            policy.check_ids(&actor(1001, 975)),
            Some(Access::PrimaryGroup)
        );
        assert_eq!(policy.check_ids(&actor(1001, 1001)), None);
    }

    #[test]
    fn supplementary_groups_come_from_proc_status() {
        let policy = AccessPolicy::new(990, Some(975));
        assert_eq!(
            policy.check_status(&actor(1001, 1001), STATUS),
            Access::SupplementaryGroup
        );
        assert_eq!(
            AccessPolicy::new(990, Some(976)).check_status(&actor(1001, 1001), STATUS),
            Access::Denied
        );
        // A reused pid now owned by someone else must not lend its groups.
        assert_eq!(
            policy.check_status(&actor(1002, 1001), STATUS),
            Access::Undeterminable
        );
        assert_eq!(
            policy.check_status(&actor(1001, 1002), STATUS),
            Access::Undeterminable
        );
        assert_eq!(
            policy.check_status(&actor(1001, 1001), "garbage"),
            Access::Undeterminable
        );
    }

    /// The moderator socket admits its own group beside the admin group, every peer as a
    /// moderator, who may moderate but not grant or switch the server.
    #[test]
    fn the_moderator_socket_admits_its_group_to_the_moderation_methods() {
        let policy = AccessPolicy::moderators(990, Some(974), Some(975));
        assert_eq!(policy.role(), Role::Moderator);
        assert_eq!(
            policy.check_ids(&actor(1001, 975)),
            Some(Access::PrimaryGroup)
        );
        assert_eq!(
            policy.check_status(&actor(1001, 1001), STATUS),
            Access::SupplementaryGroup
        );
        assert_eq!(AccessPolicy::new(990, Some(974)).role(), Role::Admin);
        assert!(Role::Moderator.allows("session.kick") && Role::Moderator.allows("account.mute"));
        assert!(
            !Role::Moderator.allows("inventory.grant") && !Role::Moderator.allows("server.lock")
        );
        assert!(Role::Admin.allows("inventory.grant"));
        assert!(
            MODERATOR_METHODS
                .iter()
                .all(|method| crate::METHODS.contains(method)),
            "every moderator method is a method"
        );
    }

    #[tokio::test]
    async fn check_denies_when_membership_is_unknowable() {
        let without_pid = Actor {
            uid: 1001,
            gid: 1001,
            pid: None,
        };
        assert_eq!(
            AccessPolicy::new(990, Some(975)).check(&without_pid).await,
            Access::Undeterminable
        );
        assert_eq!(
            AccessPolicy::new(990, None).check(&without_pid).await,
            Access::Denied
        );
        assert!(!Access::Undeterminable.is_granted());
        assert!(!Access::Denied.is_granted());
        assert!(Access::SupplementaryGroup.is_granted());
    }

    #[test]
    fn group_file_lookup() {
        let file = "root:x:0:\nwheel:x:998:rick\ntrvd-admin:x:975:rick,friend\nbad-line\n";
        assert_eq!(find_group(file, "trvd-admin"), Some(975));
        assert_eq!(find_group(file, "wheel"), Some(998));
        assert_eq!(find_group(file, "trvd"), None);
        assert_eq!(find_group(file, "bad-line"), None);
    }

    #[test]
    fn current_euid_matches_files_we_create() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            current_euid().unwrap(),
            dir.path().metadata().unwrap().uid()
        );
    }
}
