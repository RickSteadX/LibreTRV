//! The bench's frame, with no unit started and no port of its own bound: a column's troved.yaml
//! and hub entry pass troved's own checks and listen on 127.0.0.2 only, troved's unit command
//! line carries every cap, the read-back refuses a made-up cgroup folder whose cpuset or idle
//! weight is off or whose slice is not directly under the user manager, and the preflight refuses
//! a run folder in memory and the live server's AS port.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use trove_bench::column::{Column, ColumnSpec};
use trove_bench::folder::{RunFolder, RunRecord};
use trove_bench::preflight::{self, Facts};
use trove_bench::units::{Caps, SLICE, Split, TrovedUnit, read_back};
use trove_bench::{ADDRESS, Ports};
use troved::config::PlayerDeath;
use troved::world::content::{CapturedEntryContent, HubEntry, PlayerBuilder};

/// Whether `command` has `value` right after `flag`.
fn has(command: &[String], flag: &str, value: &str) -> bool {
    command
        .windows(2)
        .any(|pair| pair[0] == flag && pair[1] == value)
}

#[test]
fn a_column_is_written_for_troved_and_its_unit_runs_only_inside_the_caps() {
    // Short names keep the admin socket's path under troved's 107 bytes.
    let scratch =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("bf{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    let install = scratch.join("install");
    std::fs::create_dir_all(&install).unwrap();
    let record = RunRecord {
        started: "s".to_owned(),
        commit: "c".to_owned(),
        ..RunRecord::default()
    };
    let mut run = RunFolder::create(&scratch, record).unwrap();
    let protocol = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../protocol");
    let spec = ColumnSpec {
        install: &install,
        protocol: &protocol,
        ports: Ports::default(),
        players: 16,
    };
    let column = Column::create(&run.dir, "t01", &spec).unwrap();

    // troved takes the configuration and the entry, and listens on 127.0.0.2 only. Its worlds
    // last the whole run, a hit to 0 is a knockout, and the 16 players' connections fit.
    let text = std::fs::read_to_string(column.config()).unwrap();
    let config = troved::Config::parse(&text, column.config()).unwrap();
    assert_eq!(config.listen.as_addrs, ["127.0.0.2:26560".parse().unwrap()]);
    assert_eq!(config.listen.world, [std::net::IpAddr::from(ADDRESS)]);
    assert_eq!(config.world.public_world_address, "127.0.0.2");
    assert_eq!(config.world.lifetime, 0);
    assert_eq!(config.world.player_death, PlayerDeath::Off);
    assert_eq!(config.limits.connections_per_ip, 128);
    let shared = CapturedEntryContent::load(&config.world.entry_content).unwrap();
    HubEntry::new(&shared, Arc::new(PlayerBuilder::synthetic()), None).unwrap();
    let modes = [
        (column.config(), 0o600),
        (column.entry(), 0o600),
        (column.dir.join("entry"), 0o700),
        (column.dir.join("secrets"), 0o700),
        (run.dir.clone(), 0o700),
    ];
    for (path, mode) in modes {
        let found = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(found, mode, "{}", path.display());
    }

    // troved's unit: named, recorded, in the slice, bound to the driver, niced, idle, pinned and
    // capped.
    let (troved, stamp) = (scratch.join("troved"), run.record.started.clone());
    let unit = TrovedUnit {
        stamp: &stamp,
        column: &column,
        split: Split::FourTwo,
        troved: &troved,
        cap: Duration::from_secs(3_000),
    };
    assert!(unit.name().starts_with("troveps-bench-"));
    run.record_unit(&unit.name()).unwrap();
    assert_eq!(
        RunFolder::open(&run.dir).unwrap().record.units,
        [unit.name()]
    );
    let (command, check) = (unit.command(), unit.check_command());
    assert!(has(&command, "--unit", &unit.name()) && has(&check, "--unit", &unit.check_name()));
    assert_eq!(command[..2], ["systemd-run", "--user"]);
    assert!(has(&command, "--slice", SLICE));
    let driver = "troveps-bench-s-driver.scope";
    let properties = [
        format!("BindsTo={driver}"),
        format!("After={driver}"),
        "Nice=19".to_owned(),
        "UMask=0077".to_owned(),
        "CPUWeight=idle".to_owned(),
        "AllowedCPUs=6,7,14,15".to_owned(),
        "MemoryMax=5G".to_owned(),
        "MemorySwapMax=0".to_owned(),
        "LimitNOFILE=65536".to_owned(),
    ];
    for property in &properties {
        assert!(
            has(&command, "-p", property),
            "{property} missing from {command:?}"
        );
    }
    let tmp = format!("TMPDIR={}", column.tmp().display());
    assert!(has(&command, "-E", &tmp), "{tmp} missing from {command:?}");
    let config_path = column.config().display().to_string();
    assert!(has(&check, "--user", "--wait") && has(&check, "-p", "AllowedCPUs=6,7,14,15"));
    assert!(check.ends_with(&[
        troved.display().to_string(),
        "check-config".to_owned(),
        "--config".to_owned(),
        config_path
    ]));

    // The read-back takes a cgroup folder that shows every cap, its slice directly under the user
    // manager, and refuses one whose cpuset or idle weight is off, or whose slice is inside
    // another slice, as a dash in the slice's name would put it.
    assert!(!SLICE.trim_end_matches(".slice").contains('-'), "{SLICE}");
    let shown = [
        ("cpuset.cpus.effective", "6-7,14-15"),
        ("cpu.idle", "1"),
        ("cpu.max", "400000 100000"),
        ("memory.high", "4294967296"),
        ("memory.max", "5368709120"),
        ("memory.swap.max", "0"),
        ("pids.max", "1024"),
    ];
    let show = |cgroup: &Path| {
        std::fs::create_dir_all(cgroup).unwrap();
        std::fs::write(cgroup.join("../cpu.idle"), "1\n").unwrap();
        for (file, text) in shown {
            std::fs::write(cgroup.join(file), format!("{text}\n")).unwrap();
        }
    };
    let caps = Caps::troved(Split::FourTwo);
    let (manager, service) = (scratch.join("cgroup/user@1000.service"), "unit.service");
    let nested = manager.join("troveps.slice").join(SLICE).join(service);
    show(&nested);
    let off = read_back(&nested, &caps);
    assert!(
        matches!(off.as_slice(), [line] if line.contains("user manager")),
        "{off:?}"
    );
    let cgroup = manager.join(SLICE).join(service);
    show(&cgroup);
    assert_eq!(read_back(&cgroup, &caps), Vec::<String>::new());
    let write = |file: &str, text: &str| std::fs::write(cgroup.join(file), text).unwrap();
    write("cpuset.cpus.effective", "0-15\n");
    let off = read_back(&cgroup, &caps);
    assert!(
        matches!(off.as_slice(), [line] if line.starts_with("cpuset.cpus.effective")),
        "{off:?}"
    );
    write("cpuset.cpus.effective", "6-7,14-15\n");
    write("cpu.idle", "0\n");
    let off = read_back(&cgroup, &caps);
    assert!(
        matches!(off.as_slice(), [line] if line.starts_with("cpu.idle")),
        "{off:?}"
    );

    // The preflight takes a quiet machine, and refuses a run folder on a tmpfs and the live
    // server's AS port; a port someone holds does not bind.
    let mountinfo = "22 1 0:21 / / rw - btrfs /dev/nvme0n1p2 rw\n\
                     35 22 0:31 / /home/someone/ram rw,nosuid - tmpfs tmpfs rw\n";
    let facts_at = |root: &str| Facts {
        root: root.into(),
        root_fs: preflight::fs_type(mountinfo, Path::new(root)),
        temp: Some("/tmp".into()),
        disk_free: 400 << 30,
        memory_available: 23 << 30,
        cpu_pressure: 1.0,
        ports_taken: Vec::new(),
        cpus_online: (0..16).collect(),
        units: Ok(Vec::new()),
        lock_held: false,
        install: Ok("STABLE-103-457-A-339204".to_owned()),
        neighbours: Vec::new(),
    };
    let refusals =
        |facts: &Facts, ports| preflight::judge(facts, ports, Split::FourTwo, true).refusals;
    let quiet = facts_at("/home/someone/bench");
    assert_eq!(refusals(&quiet, Ports::default()), Vec::<String>::new());
    let in_memory = refusals(&facts_at("/home/someone/ram/bench"), Ports::default());
    assert!(
        matches!(in_memory.as_slice(), [line] if line.contains("tmpfs")),
        "{in_memory:?}"
    );
    let owner = Ports {
        as_port: 6_560,
        ..Ports::default()
    };
    let owners = refusals(&quiet, owner);
    assert!(
        matches!(owners.as_slice(), [line] if line.contains("6560")),
        "{owners:?}"
    );
    let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let held = held.local_addr().unwrap();
    assert!(!preflight::bindable(held.ip(), held.port()));

    std::fs::remove_dir_all(&scratch).unwrap();
}
