//! Lustre filesystem model — LNet networks, MGS/MDT/OST targets,
//! mount options, and `lctl`/`lfs` command surface.
//!
//! Lustre components: MGS (management), MDT (metadata target per FS),
//! OST (object storage target). Targets are named
//! `fsname-mdtN` / `fsname-ostN` on an LNet NID.

use std::collections::BTreeMap;

/// LNet network identifier, e.g. `tcp`, `o2ib`, `gni`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LNet {
    /// Network type.
    pub net_type: String,
    /// TCP net: IP; IB net: fabric name.
    pub net_name: String,
    /// Interfaces: `eth0` / `mlx5_0` … with optional peer IP.
    pub interfaces: Vec<LNetInterface>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LNetInterface {
    pub name: String,
    /// Peer address for routed networks (TCP `ip@host:port`).
    pub peer: Option<String>,
}

impl LNet {
    /// Form a NID for an interface: `10.0.0.1@tcp0` / `mlx5_0@o2ib0`.
    pub fn nid(&self, iface: &str, index: usize) -> String {
        let host = self
            .interfaces
            .iter()
            .find(|i| i.name == iface)
            .and_then(|i| i.peer.clone())
            .unwrap_or_else(|| iface.to_string());
        format!("{host}@{}{index}", self.net_type)
    }

    /// Parse an lnet.conf `[net]` section.
    /// Format: `net tcp0 interfaces=eth0` / `net o2ib0 interfaces=mlx5_0`.
    pub fn parse_net_line(line: &str) -> Option<Self> {
        let line = line.trim();
        let rest = line.strip_prefix("net ")?.trim();
        // rest = "<nettype><N> interfaces=<i1,i2> [peer=<ip>]"
        let mut parts = rest.split_whitespace();
        let name_field = parts.next()?;
        // net names are "<type><index>" where type may contain digits
        // (e.g. o2ib0) — match known LNet types first.
        const NET_TYPES: &[&str] = &["socklnd", "o2ib", "gni", "tcp", "iib", "ptlqd"];
        let split_at = NET_TYPES
            .iter()
            .find(|t| {
                name_field.starts_with(**t)
                    && name_field[t.len()..].chars().all(|c| c.is_ascii_digit())
                    && name_field.len() > t.len()
            })
            .map(|t| t.len())
            .or_else(|| name_field.find(|c: char| c.is_ascii_digit()))?;
        let (net_type, net_name) = name_field.split_at(split_at);
        let mut interfaces = Vec::new();
        for kv in parts {
            if let Some(v) = kv.strip_prefix("interfaces=") {
                for i in v.split(',') {
                    interfaces.push(LNetInterface {
                        name: i.to_string(),
                        peer: None,
                    });
                }
            }
        }
        Some(Self {
            net_type: net_type.to_string(),
            net_name: net_name.to_string(),
            interfaces,
        })
    }
}

/// Lustre target kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    /// Management server (MGS).
    Mgs,
    /// Metadata target (MDT).
    Mdt,
    /// Object storage target (OST).
    Ost,
}

/// A Lustre target definition (from `lctl add` / conf file).
#[derive(Debug, Clone)]
pub struct Target {
    /// Filesystem short name (e.g. "scratch").
    pub fs_name: String,
    pub kind: TargetKind,
    /// Index within kind (mdt1 → 1, ost0 → 0).
    pub index: u32,
    /// LNet NID hosting the target.
    pub nid: String,
    /// Comma-separated devices for OSTs.
    pub devices: Vec<String>,
    /// Read-only flag (failover targets).
    pub read_only: bool,
}

impl Target {
    /// Canonical target name: `scratch-mdt1`, `scratch-ost0`.
    pub fn name(&self) -> String {
        if self.kind == TargetKind::Mgs {
            return "MGS".to_string();
        }
        let k = match self.kind {
            TargetKind::Mgs => "mgs",
            TargetKind::Mdt => "mdt",
            TargetKind::Ost => "ost",
        };
        format!("{}-{}{}", self.fs_name, k, self.index)
    }

    /// MGS NID special case: `MGS` kind is not indexed the same way.
    pub fn mgs_name() -> &'static str {
        "MGS"
    }
}

/// Parse a target spec string like `scratch-mdt1@10.0.0.1@tcp0` or
/// bare `scratch-ost0`.
pub fn parse_target(spec: &str) -> Option<Target> {
    // strip @nid
    let (target, nid) = match spec.split_once('@') {
        Some((t, n)) => (t, n.to_string()),
        None => (spec, String::new()),
    };
    if target.eq_ignore_ascii_case("mgs") {
        return Some(Target {
            fs_name: String::new(),
            kind: TargetKind::Mgs,
            index: 0,
            nid,
            devices: Vec::new(),
            read_only: false,
        });
    }
    // find -mdtN/-ostN/-mgs suffix
    for (suffix, kind) in [
        ("-mdt", TargetKind::Mdt),
        ("-ost", TargetKind::Ost),
        ("-mgs", TargetKind::Mgs),
    ] {
        if let Some(pos) = target.find(suffix) {
            let fs_name = &target[..pos];
            let idx_str = &target[pos + suffix.len()..];
            let index: u32 = if kind == TargetKind::Mgs {
                0
            } else {
                idx_str.parse().ok()?
            };
            return Some(Target {
                fs_name: fs_name.to_string(),
                kind,
                index,
                nid,
                devices: Vec::new(),
                read_only: false,
            });
        }
    }
    None
}

/// Mount options for `mount -t lustre`.
#[derive(Debug, Clone, Default)]
pub struct MountOpts {
    /// MGS NID(s), comma-separated.
    pub mgs_nids: Vec<String>,
    /// Filesystem name.
    pub fs_name: Option<String>,
    /// Local flock mode: `localflock` | `flock` | `nolock`.
    pub flock: Option<String>,
    /// `enable_acl` yes/no.
    pub enable_acl: Option<bool>,
    /// `user_fid2path` radius.
    pub user_fid2path: Option<u32>,
    /// `max_secs_inactive`.
    pub max_secs_inactive: Option<u32>,
    /// `noauto_upcall`.
    pub noauto_upcall: Option<bool>,
    /// `skip_lfsck_on_mnt`.
    pub skip_lfsck: Option<bool>,
    /// Extra raw options.
    pub extra: Vec<String>,
}

impl MountOpts {
    /// Parse `-o` option string: `mgs1=10.0.0.1@tcp0,mgs2=...:fsname flock`.
    pub fn parse(opts: &str) -> Self {
        let mut m = Self::default();
        for part in opts.split(',') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            if let Some((k, v)) = part.split_once('=') {
                match k {
                    "mgs1" | "mgs2" | "mgs3" | "mgs4" => {
                        // value may carry ":fsname" after the NID list
                        let (nids, fsname) = match v.split_once(':') {
                            Some((n, f)) => (n, Some(f)),
                            None => (v, None),
                        };
                        for nid in nids.split(',') {
                            if !nid.is_empty() {
                                m.mgs_nids.push(nid.to_string());
                            }
                        }
                        if let Some(f) = fsname {
                            if !f.is_empty() {
                                m.fs_name = Some(f.to_string());
                            }
                        }
                    }
                    "flock" => {}
                    "user_fid2path" => m.user_fid2path = v.parse().ok(),
                    "max_secs_inactive" => m.max_secs_inactive = v.parse().ok(),
                    _ => m.extra.push(part.to_string()),
                }
            } else {
                match part {
                    "localflock" => m.flock = Some("localflock".into()),
                    "flock" => m.flock = Some("flock".into()),
                    "nolock" => m.flock = Some("nolock".into()),
                    "enable_acl" => m.enable_acl = Some(true),
                    "noenable_acl" => m.enable_acl = Some(false),
                    "noauto_upcall" => m.noauto_upcall = Some(true),
                    "skip_lfsck_on_mnt" => m.skip_lfsck = Some(true),
                    _ => {
                        // bare token: fsname or numeric option like user_fid2path=24
                        if part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                            && !part.contains('_')
                        {
                            if m.fs_name.is_none() {
                                m.fs_name = Some(part.to_string());
                            } else {
                                m.extra.push(part.to_string());
                            }
                        } else {
                            // key=value without comma split (e.g. user_fid2path=24 embedded)
                            if let Some((k, v)) = part.split_once('=') {
                                match k {
                                    "user_fid2path" => m.user_fid2path = v.parse().ok(),
                                    "max_secs_inactive" => m.max_secs_inactive = v.parse().ok(),
                                    _ => m.extra.push(part.to_string()),
                                }
                            } else {
                                m.extra.push(part.to_string());
                            }
                        }
                    }
                }
            }
        }
        m
    }
}

/// `lfs quota` report row.
#[derive(Debug, Clone, PartialEq)]
pub struct QuotaReport {
    pub fs_name: String,
    pub id: u64,
    pub used: u64,
    pub hard_limit: Option<u64>,
    pub soft_limit: Option<u64>,
    pub grace: Option<String>,
}

/// `lfs getname` result: path ↔ FID mapping.
#[derive(Debug, Clone, PartialEq)]
pub struct FidMapping {
    pub fid: String,
    pub path: String,
    /// Parent FID for the path component.
    pub parent: Option<String>,
}

/// Validations on a set of targets for one filesystem.
#[derive(Debug, Clone, PartialEq)]
pub enum LustreIssue {
    /// MDT index gap (mdt0 and mdt2 but no mdt1).
    MdtGap { missing: u32 },
    /// OST count mismatch vs MDT (stripe count exceeds OSTs).
    TooFewOsts { osts: usize, needed: u32 },
    /// Duplicate target name.
    DuplicateTarget { name: String },
    /// Target on unknown NID.
    UnknownNid { target: String, nid: String },
    /// MGS missing entirely.
    NoMgs,
}

/// Check a filesystem's target set.
pub fn validate_fs(targets: &[Target], known_nids: &[String]) -> Vec<LustreIssue> {
    let mut issues = Vec::new();
    let mut names = BTreeMap::new();
    let mut mdts: Vec<u32> = targets
        .iter()
        .filter(|t| t.kind == TargetKind::Mdt)
        .map(|t| t.index)
        .collect();
    let osts = targets.iter().filter(|t| t.kind == TargetKind::Ost).count();
    let has_mgs = targets.iter().any(|t| t.kind == TargetKind::Mgs);

    if !has_mgs {
        issues.push(LustreIssue::NoMgs);
    }
    mdts.sort_unstable();
    mdts.dedup();
    for w in mdts.windows(2) {
        if w[1] > w[0] + 1 {
            for missing in w[0] + 1..w[1] {
                issues.push(LustreIssue::MdtGap { missing });
            }
        }
    }
    // stripe count heuristic: stripe_count can't exceed OST count
    // (caller passes needed via validate call sites; default 1)
    if osts == 0 {
        issues.push(LustreIssue::TooFewOsts { osts, needed: 1 });
    }
    for t in targets {
        let n = t.name();
        if names.insert(n.clone(), ()).is_some() {
            issues.push(LustreIssue::DuplicateTarget { name: n.clone() });
        }
        if !known_nids.is_empty() && !t.nid.is_empty() && !known_nids.contains(&t.nid) {
            issues.push(LustreIssue::UnknownNid {
                target: n.clone(),
                nid: t.nid.clone(),
            });
        }
    }
    issues
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lnet_parse_and_nid() {
        let net = LNet::parse_net_line("net tcp0 interfaces=eth0,eth1").unwrap();
        assert_eq!(net.net_type, "tcp");
        assert_eq!(net.net_name, "0");
        assert_eq!(net.interfaces.len(), 2);
        assert_eq!(net.nid("eth0", 0), "eth0@tcp0");
        let ib = LNet::parse_net_line("net o2ib0 interfaces=mlx5_0").unwrap();
        assert_eq!(ib.net_type, "o2ib");
        assert_eq!(ib.nid("mlx5_0", 1), "mlx5_0@o2ib1");
    }

    #[test]
    fn target_names() {
        let t = parse_target("scratch-mdt1@10.0.0.1@tcp0").unwrap();
        assert_eq!(t.name(), "scratch-mdt1");
        assert_eq!(t.kind, TargetKind::Mdt);
        assert_eq!(t.index, 1);
        assert_eq!(t.nid, "10.0.0.1@tcp0");
        let m = parse_target("MGS").unwrap();
        assert_eq!(m.kind, TargetKind::Mgs);
        let o = parse_target("scratch-ost0").unwrap();
        assert_eq!(o.name(), "scratch-ost0");
        assert!(parse_target("bogus").is_none());
    }

    #[test]
    fn mount_opts_parse() {
        let m = MountOpts::parse(
            "mgs1=10.0.0.1@tcp0,mgs2=10.0.0.2@tcp0:fsname,localflock,enable_acl,user_fid2path=24",
        );
        assert_eq!(
            m.mgs_nids,
            vec!["10.0.0.1@tcp0".to_string(), "10.0.0.2@tcp0".to_string()]
        );
        assert_eq!(m.flock.as_deref(), Some("localflock"));
        assert_eq!(m.enable_acl, Some(true));
        assert_eq!(m.fs_name.as_deref(), Some("fsname"));
        assert_eq!(m.user_fid2path, Some(24));
    }

    #[test]
    fn validate_detects_issues() {
        let nid = "10.0.0.1@tcp0".to_string();
        let targets = vec![
            Target {
                fs_name: "fs".into(),
                kind: TargetKind::Mgs,
                index: 0,
                nid: nid.clone(),
                devices: vec![],
                read_only: false,
            },
            Target {
                fs_name: "fs".into(),
                kind: TargetKind::Mdt,
                index: 0,
                nid: nid.clone(),
                devices: vec![],
                read_only: false,
            },
            Target {
                fs_name: "fs".into(),
                kind: TargetKind::Mdt,
                index: 2,
                nid: nid.clone(),
                devices: vec![],
                read_only: false,
            },
            Target {
                fs_name: "fs".into(),
                kind: TargetKind::Ost,
                index: 0,
                nid,
                devices: vec![],
                read_only: false,
            },
        ];
        let issues = validate_fs(&targets, &["10.0.0.1@tcp0".to_string()]);
        assert!(issues.contains(&LustreIssue::MdtGap { missing: 1 }));
        // no duplicates, nid known
        let bad = validate_fs(&targets, &["9.9.9.9@tcp0".to_string()]);
        assert!(bad
            .iter()
            .any(|i| matches!(i, LustreIssue::UnknownNid { .. })));
        // no MGS
        let no_mgs: Vec<_> = targets
            .iter()
            .filter(|t| t.kind != TargetKind::Mgs)
            .cloned()
            .collect();
        assert!(validate_fs(&no_mgs, &[]).contains(&LustreIssue::NoMgs));
    }

    #[test]
    fn quota_and_fid_models() {
        let q = QuotaReport {
            fs_name: "fs".into(),
            id: 1000,
            used: 1 << 30,
            hard_limit: Some(1 << 34),
            soft_limit: None,
            grace: None,
        };
        assert_eq!(q.id, 1000);
        let f = FidMapping {
            fid: "0x20000000000:0x1:0x0".into(),
            path: "/dir/file".into(),
            parent: Some("0x20000000000:0x1".into()),
        };
        assert!(f.parent.is_some());
    }
}
