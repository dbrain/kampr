use crate::darwin::{ProcFileInfo, fds};
use crate::listen::{Listener, reachable_here};
use std::mem::{MaybeUninit, size_of};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

// `<sys/proc_info.h>`, none of which libc carries.
const PROC_PIDFDSOCKETINFO: libc::c_int = 3;
const SOCKINFO_TCP: libc::c_int = 2;
const TSI_S_LISTEN: libc::c_int = 1;
const INI_IPV4: u8 = 0x1;

// The structs below are laid out only as far as the TCP state; the kernel's `socket_fdinfo` goes
// on past them, so it is read into a buffer larger than the whole of it.
#[allow(dead_code)]
#[repr(C)]
struct VinfoStat {
    dev: u32,
    mode: u16,
    nlink: u16,
    ino: u64,
    uid: libc::uid_t,
    gid: libc::gid_t,
    times: [i64; 8],
    size: libc::off_t,
    blocks: i64,
    blksize: i32,
    flags: u32,
    gen_: u32,
    rdev: u32,
    qspare: [i64; 2],
}

#[allow(dead_code)]
#[repr(C)]
struct SockbufInfo {
    cc: u32,
    hiwat: u32,
    mbcnt: u32,
    mbmax: u32,
    lowat: u32,
    flags: i16,
    timeo: i16,
}

#[allow(dead_code)]
#[repr(C)]
struct InSockinfo {
    fport: libc::c_int,
    lport: libc::c_int,
    gencnt: u64,
    flags: u32,
    flow: u32,
    vflag: u8,
    ip_ttl: u8,
    rfu_1: u32,
    faddr: [u8; 16],
    laddr: [u8; 16],
    v4_tos: u8,
    v6: InSockinfoV6,
}

#[allow(dead_code)]
#[repr(C)]
struct InSockinfoV6 {
    hlim: u8,
    cksum: libc::c_int,
    ifindex: u16,
    hops: i16,
}

#[allow(dead_code)]
#[repr(C)]
struct SocketInfo {
    stat: VinfoStat,
    so: u64,
    pcb: u64,
    kind_type: libc::c_int,
    protocol: libc::c_int,
    family: libc::c_int,
    shorts: [i16; 8],
    oobmark: u32,
    rcv: SockbufInfo,
    snd: SockbufInfo,
    kind: libc::c_int,
    rfu_1: u32,
    ini: InSockinfo,
    tcp_state: libc::c_int,
}

#[allow(dead_code)]
#[repr(C)]
struct SocketFdInfo {
    pfi: ProcFileInfo,
    psi: SocketInfo,
}

pub(crate) fn listening() -> Vec<Listener> {
    let own = &crate::addresses();
    pids()
        .into_iter()
        .flat_map(|pid| {
            fds(pid)
                .unwrap_or_default()
                .into_iter()
                .filter(|fd| fd.proc_fdtype == libc::PROX_FDTYPE_SOCKET as u32)
                .filter_map(move |fd| listener(pid, fd.proc_fd, own))
        })
        .collect()
}

fn pids() -> Vec<u32> {
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    let Ok(count) = usize::try_from(count) else {
        return Vec::new();
    };
    let room = count + 64;
    let mut pids = vec![0 as libc::pid_t; room];
    let bytes = (room * size_of::<libc::pid_t>()) as libc::c_int;
    let got = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    let got = usize::try_from(got).unwrap_or_default().min(room);
    pids[..got]
        .iter()
        .filter_map(|&p| u32::try_from(p).ok().filter(|&p| p > 0))
        .collect()
}

fn listener(pid: u32, fd: i32, own: &[IpAddr]) -> Option<Listener> {
    let mut buf = MaybeUninit::<[u64; 256]>::zeroed();
    let room = size_of::<[u64; 256]>() as libc::c_int;
    let got = unsafe {
        libc::proc_pidfdinfo(
            pid as libc::c_int,
            fd,
            PROC_PIDFDSOCKETINFO,
            buf.as_mut_ptr().cast(),
            room,
        )
    };
    if usize::try_from(got).ok()? < size_of::<SocketFdInfo>() {
        return None;
    }
    let info = unsafe { buf.as_ptr().cast::<SocketFdInfo>().read() };
    let psi = &info.psi;
    if psi.kind != SOCKINFO_TCP || psi.tcp_state != TSI_S_LISTEN {
        return None;
    }
    let laddr = psi.ini.laddr;
    let ip: IpAddr = match psi.ini.vflag & INI_IPV4 {
        0 => Ipv6Addr::from(laddr).into(),
        _ => Ipv4Addr::new(laddr[12], laddr[13], laddr[14], laddr[15]).into(),
    };
    reachable_here(ip, own).then(|| Listener {
        port: u16::from_be(psi.ini.lport as u16),
        pid: Some(pid),
    })
}

pub(crate) fn ephemeral_ports() -> Option<std::ops::RangeInclusive<u16>> {
    let read = |name: &std::ffi::CStr| {
        let mut value: libc::c_int = 0;
        let mut len = size_of::<libc::c_int>();
        // SAFETY: `value` is an int and `len` says so; nothing is written.
        let got = unsafe {
            libc::sysctlbyname(
                name.as_ptr(),
                (&raw mut value).cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        (got == 0).then(|| u16::try_from(value).ok()).flatten()
    };
    let first = read(c"net.inet.ip.portrange.first")?;
    let last = read(c"net.inet.ip.portrange.last")?;
    (first <= last).then_some(first..=last)
}
