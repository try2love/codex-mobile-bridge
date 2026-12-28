//! Windows process arguments and exact IPv4 loopback listener ownership.
use anyhow::{Result, ensure};
use std::collections::BTreeSet;
use windows_sys::Win32::{
    Foundation::{ERROR_INSUFFICIENT_BUFFER, LocalFree},
    NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID,
        TCP_TABLE_OWNER_PID_LISTENER,
    },
    Networking::WinSock::{AF_INET, AF_INET6},
    UI::Shell::CommandLineToArgvW,
};

pub(crate) fn arguments(command: String) -> Result<Vec<String>> {
    let utf16 = command.encode_utf16().chain([0]).collect::<Vec<_>>();
    let mut count = 0;
    // SAFETY: the input is NUL terminated and the system owns the contiguous
    // argument allocation until LocalFree. Copy each string before releasing it.
    unsafe {
        let raw = CommandLineToArgvW(utf16.as_ptr(), &mut count);
        ensure!(!raw.is_null(), "无法核验原生进程参数");
        let args = std::slice::from_raw_parts(raw, count as usize)
            .iter()
            .map(|&argument| {
                let mut len = 0;
                while *argument.add(len) != 0 {
                    len += 1;
                }
                String::from_utf16(std::slice::from_raw_parts(argument, len))
            })
            .collect::<Result<Vec<_>, _>>();
        LocalFree(raw.cast());
        Ok(args?)
    }
}

// A port is eligible only when a single IPv4 loopback listener owns it and
// the IPv6 table contains no other listener on that port.
fn table(family: u16) -> Result<Vec<u32>> {
    let mut buffer = vec![0u32; 1024];
    for _ in 0..3 {
        let mut bytes = (buffer.len() * size_of::<u32>()) as u32;
        // SAFETY: the initialized DWORD buffer has exactly the declared capacity.
        let rc = unsafe {
            GetExtendedTcpTable(
                buffer.as_mut_ptr().cast(),
                &mut bytes,
                0,
                family.into(),
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if rc == 0 {
            return Ok(buffer);
        }
        ensure!(
            rc == ERROR_INSUFFICIENT_BUFFER && (4..=8 * 1024 * 1024).contains(&bytes),
            "监听表不可用"
        );
        buffer.resize((bytes as usize).div_ceil(size_of::<u32>()), 0);
    }
    anyhow::bail!("监听表已变化")
}

pub(crate) fn owned_ports(pid: u32, candidates: &BTreeSet<u16>) -> Result<Vec<u16>> {
    let ipv4 = table(AF_INET)?;
    let ipv6 = table(AF_INET6)?;
    let count4 = ipv4[0] as usize;
    let count6 = ipv6[0] as usize;
    ensure!(count4 <= size_of_val(&ipv4[1..]) / size_of::<MIB_TCPROW_OWNER_PID>());
    ensure!(count6 <= size_of_val(&ipv6[1..]) / size_of::<MIB_TCP6ROW_OWNER_PID>());
    // SAFETY: both owner tables are a count followed by DWORD-aligned POD
    // rows. Their checked lengths fit in the live buffers above.
    let (v4, v6) = unsafe {
        (
            std::slice::from_raw_parts(ipv4[1..].as_ptr().cast::<MIB_TCPROW_OWNER_PID>(), count4),
            std::slice::from_raw_parts(ipv6[1..].as_ptr().cast::<MIB_TCP6ROW_OWNER_PID>(), count6),
        )
    };
    let mut ports = vec![];
    for &port in candidates {
        let number = u32::from(port.to_be());
        let mut matches = v4.iter().filter(|row| row.dwLocalPort == number);
        if let Some(row) = matches.next()
            && row.dwOwningPid == pid
            && row.dwLocalAddr.to_ne_bytes() == [127, 0, 0, 1]
            && matches.next().is_none()
            && !v6.iter().any(|row| row.dwLocalPort == number)
        {
            ports.push(port);
        }
    }
    Ok(ports)
}
