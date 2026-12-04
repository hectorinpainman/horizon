//! HORIZON virtual network (Milestone 4).
//!
//! The guest's network card is connected to a virtual router inside
//! HORIZON. The router answers ARP for the gateway, and offers loopback
//! services so the guest's network code can be tested end to end:
//!
//! * ICMP echo (ping) to the gateway 10.0.2.2
//! * UDP echo on 10.0.2.2:7
//! * TCP echo on 10.0.2.2:7 (handshake, data, close; state is tracked)
//!
//! Every IPv4, ICMP, UDP and TCP checksum is verified; bad packets are
//! counted and dropped.
//!
//! Traffic to anywhere else would need a real network path. A web page
//! cannot send raw TCP or UDP (see README), so the router refuses it
//! explicitly with ICMP "communication administratively prohibited"
//! (type 3, code 13) and records why. Browser transports (fetch,
//! WebSocket, WebRTC) can be attached later for the traffic they can carry.

use std::collections::{BTreeMap, VecDeque};

pub const GUEST_MAC: [u8; 6] = [0x52, 0x54, 0x00, 0x12, 0x34, 0x56];
pub const GW_MAC: [u8; 6] = [0x52, 0x54, 0x00, 0x12, 0x34, 0x02];
pub const GUEST_IP: [u8; 4] = [10, 0, 2, 15];
pub const GW_IP: [u8; 4] = [10, 0, 2, 2];
pub const ECHO_PORT: u16 = 7;
pub const MTU: usize = 1500;

#[derive(Default, Debug, Clone, Copy, PartialEq)]
pub struct Stats {
    pub frames_in: u64,
    pub frames_out: u64,
    pub bad_checksum: u64,
    pub arp: u64,
    pub icmp: u64,
    pub udp: u64,
    pub tcp: u64,
    /// Packets for the outside world that no browser transport can carry.
    pub blocked: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TcpState {
    SynReceived,
    Established,
    LastAck,
}

#[derive(Debug, Clone, Copy)]
pub struct Tcb {
    pub state: TcpState,
    snd_nxt: u32,
    rcv_nxt: u32,
}

#[derive(Default)]
pub struct Net {
    /// Frames waiting for the guest to receive.
    pub rx: VecDeque<Vec<u8>>,
    pub stats: Stats,
    /// TCP connections to the echo service, by guest port.
    pub tcp: BTreeMap<u16, Tcb>,
    /// Human-readable notes (e.g. why traffic was refused), newest last.
    pub log: Vec<String>,
    iss: u32,
}

// ---------------------------------------------------------------- checksums

/// Internet checksum (RFC 1071) of `data`, starting from `sum`.
pub fn checksum(data: &[u8], mut sum: u32) -> u16 {
    for c in data.chunks(2) {
        sum += (c[0] as u32) << 8 | *c.get(1).unwrap_or(&0) as u32;
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

/// Partial sum of the IPv4 pseudo header for UDP/TCP.
pub fn pseudo(src: &[u8], dst: &[u8], proto: u8, len: usize) -> u32 {
    let mut s = 0u32;
    for c in src.chunks(2).chain(dst.chunks(2)) {
        s += (c[0] as u32) << 8 | c[1] as u32;
    }
    s + proto as u32 + len as u32
}

fn be16(b: &[u8], o: usize) -> u16 {
    u16::from_be_bytes([b[o], b[o + 1]])
}
fn be32(b: &[u8], o: usize) -> u32 {
    u32::from_be_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

// ---------------------------------------------------------------- builders

pub fn ethernet(dst: [u8; 6], src: [u8; 6], ty: u16, payload: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(14 + payload.len());
    f.extend_from_slice(&dst);
    f.extend_from_slice(&src);
    f.extend_from_slice(&ty.to_be_bytes());
    f.extend_from_slice(payload);
    f
}

pub fn ipv4(src: [u8; 4], dst: [u8; 4], proto: u8, payload: &[u8]) -> Vec<u8> {
    let len = 20 + payload.len();
    let mut p = vec![0x45, 0, (len >> 8) as u8, len as u8, 0, 0, 0x40, 0, 64, proto, 0, 0];
    p.extend_from_slice(&src);
    p.extend_from_slice(&dst);
    let c = checksum(&p, 0);
    p[10..12].copy_from_slice(&c.to_be_bytes());
    p.extend_from_slice(payload);
    p
}

pub fn udp(src: [u8; 4], dst: [u8; 4], sport: u16, dport: u16, data: &[u8]) -> Vec<u8> {
    let len = 8 + data.len();
    let mut u = Vec::with_capacity(len);
    u.extend_from_slice(&sport.to_be_bytes());
    u.extend_from_slice(&dport.to_be_bytes());
    u.extend_from_slice(&(len as u16).to_be_bytes());
    u.extend_from_slice(&[0, 0]);
    u.extend_from_slice(data);
    let mut c = checksum(&u, pseudo(&src, &dst, 17, len));
    if c == 0 {
        c = 0xffff;
    }
    u[6..8].copy_from_slice(&c.to_be_bytes());
    ipv4(src, dst, 17, &u)
}

#[allow(clippy::too_many_arguments)]
pub fn tcp(src: [u8; 4], dst: [u8; 4], sport: u16, dport: u16, seq: u32, ack: u32, flags: u8, data: &[u8]) -> Vec<u8> {
    let mut t = Vec::with_capacity(20 + data.len());
    t.extend_from_slice(&sport.to_be_bytes());
    t.extend_from_slice(&dport.to_be_bytes());
    t.extend_from_slice(&seq.to_be_bytes());
    t.extend_from_slice(&ack.to_be_bytes());
    t.extend_from_slice(&[0x50, flags, 0xff, 0xff, 0, 0, 0, 0]);
    t.extend_from_slice(data);
    let c = checksum(&t, pseudo(&src, &dst, 6, t.len()));
    t[16..18].copy_from_slice(&c.to_be_bytes());
    ipv4(src, dst, 6, &t)
}

pub const FIN: u8 = 1;
pub const SYN: u8 = 2;
pub const RST: u8 = 4;
pub const PSH: u8 = 8;
pub const ACK: u8 = 16;

// ---------------------------------------------------------------- router

impl Net {
    fn send_ip(&mut self, packet: Vec<u8>) {
        self.rx.push_back(ethernet(GUEST_MAC, GW_MAC, 0x0800, &packet));
        self.stats.frames_out += 1;
    }

    fn note(&mut self, s: String) {
        if self.log.len() >= 64 {
            self.log.remove(0);
        }
        self.log.push(s);
    }

    /// ICMP error about the IP packet `orig` (header + first 8 bytes echoed).
    fn icmp_unreachable(&mut self, code: u8, orig: &[u8]) {
        let ihl = ((orig[0] & 15) as usize) * 4;
        let quote = &orig[..(ihl + 8).min(orig.len())];
        let mut m = vec![3, code, 0, 0, 0, 0, 0, 0];
        m.extend_from_slice(quote);
        let c = checksum(&m, 0);
        m[2..4].copy_from_slice(&c.to_be_bytes());
        let src: [u8; 4] = orig[12..16].try_into().unwrap();
        self.send_ip(ipv4(GW_IP, src, 1, &m));
    }

    /// Handle one Ethernet frame sent by the guest.
    pub fn handle(&mut self, f: &[u8]) {
        self.stats.frames_in += 1;
        if f.len() < 14 || f.len() > MTU + 14 {
            return;
        }
        match be16(f, 12) {
            0x0806 => self.arp(&f[14..]),
            0x0800 => self.ip(&f[14..]),
            _ => {}
        }
    }

    fn arp(&mut self, a: &[u8]) {
        // request (op 1) for the gateway's address
        if a.len() < 28 || be16(a, 6) != 1 || a[24..28] != GW_IP {
            return;
        }
        self.stats.arp += 1;
        let mut r = vec![0, 1, 8, 0, 6, 4, 0, 2];
        r.extend_from_slice(&GW_MAC);
        r.extend_from_slice(&GW_IP);
        r.extend_from_slice(&a[8..18]); // sender MAC + IP become target
        let dst: [u8; 6] = a[8..14].try_into().unwrap();
        self.rx.push_back(ethernet(dst, GW_MAC, 0x0806, &r));
        self.stats.frames_out += 1;
    }

    fn ip(&mut self, p: &[u8]) {
        if p.len() < 20 || p[0] >> 4 != 4 {
            return;
        }
        let ihl = ((p[0] & 15) as usize) * 4;
        let total = be16(p, 2) as usize;
        if ihl < 20 || total < ihl || total > p.len() || checksum(&p[..ihl], 0) != 0 {
            self.stats.bad_checksum += 1;
            return;
        }
        let p = &p[..total];
        let (src, dst): ([u8; 4], [u8; 4]) = (p[12..16].try_into().unwrap(), p[16..20].try_into().unwrap());
        let body = &p[ihl..];
        let proto = p[9];
        // transport checksums
        let ok = match proto {
            1 => checksum(body, 0) == 0,
            17 => body.len() >= 8 && (be16(body, 6) == 0 || checksum(body, pseudo(&src, &dst, 17, body.len())) == 0),
            6 => body.len() >= 20 && checksum(body, pseudo(&src, &dst, 6, body.len())) == 0,
            _ => true,
        };
        if !ok {
            self.stats.bad_checksum += 1;
            return;
        }
        if dst != GW_IP {
            if matches!(proto, 6 | 17) {
                self.stats.blocked += 1;
                let what = if proto == 6 { "TCP" } else { "UDP" };
                let port = be16(body, 2);
                self.note(format!(
                    "{what} to {}.{}.{}.{}:{port} refused: a web page cannot send raw {what}, and no browser transport is attached",
                    dst[0], dst[1], dst[2], dst[3]
                ));
                self.icmp_unreachable(13, p);
            }
            return;
        }
        match proto {
            1 if body.len() >= 8 && body[0] == 8 => {
                // echo request -> reply
                self.stats.icmp += 1;
                let mut r = body.to_vec();
                r[0] = 0;
                r[2] = 0;
                r[3] = 0;
                let c = checksum(&r, 0);
                r[2..4].copy_from_slice(&c.to_be_bytes());
                self.send_ip(ipv4(GW_IP, src, 1, &r));
            }
            17 => {
                self.stats.udp += 1;
                let (sport, dport) = (be16(body, 0), be16(body, 2));
                let len = (be16(body, 4) as usize).min(body.len());
                if dport == ECHO_PORT {
                    let data = body[8..len].to_vec();
                    self.send_ip(udp(GW_IP, src, ECHO_PORT, sport, &data));
                } else {
                    self.icmp_unreachable(3, p); // port unreachable
                }
            }
            6 => {
                self.stats.tcp += 1;
                self.tcp_in(src, body);
            }
            _ => {}
        }
    }

    fn tcp_in(&mut self, src: [u8; 4], t: &[u8]) {
        let (sport, dport, seq, ack) = (be16(t, 0), be16(t, 2), be32(t, 4), be32(t, 8));
        let flags = t[13];
        let off = ((t[12] >> 4) as usize) * 4;
        let data = t.get(off..).unwrap_or(&[]);
        let reply = |s: &mut Net, seq: u32, ack: u32, fl: u8, d: &[u8]| {
            s.send_ip(tcp(GW_IP, src, dport, sport, seq, ack, fl, d));
        };
        if flags & RST != 0 {
            self.tcp.remove(&sport);
            return;
        }
        if dport != ECHO_PORT {
            // nothing listening: reset
            let a = seq.wrapping_add(data.len() as u32 + (flags & (SYN | FIN) != 0) as u32);
            reply(self, if flags & ACK != 0 { ack } else { 0 }, a, RST | ACK, &[]);
            return;
        }
        let Some(mut c) = self.tcp.get(&sport).copied() else {
            if flags & SYN != 0 && flags & ACK == 0 {
                self.iss = self.iss.wrapping_add(0x1234_5678);
                let c = Tcb { state: TcpState::SynReceived, snd_nxt: self.iss.wrapping_add(1), rcv_nxt: seq.wrapping_add(1) };
                self.tcp.insert(sport, c);
                reply(self, self.iss, c.rcv_nxt, SYN | ACK, &[]);
            } else {
                reply(self, ack, 0, RST, &[]);
            }
            return;
        };
        if c.state == TcpState::SynReceived {
            if flags & ACK != 0 && ack == c.snd_nxt {
                c.state = TcpState::Established;
            } else {
                return;
            }
        }
        if c.state == TcpState::LastAck {
            if flags & ACK != 0 && ack == c.snd_nxt {
                self.tcp.remove(&sport);
            }
            return;
        }
        // Established: accept in-order data and echo it back
        if seq != c.rcv_nxt {
            reply(self, c.snd_nxt, c.rcv_nxt, ACK, &[]); // duplicate ACK
            self.tcp.insert(sport, c);
            return;
        }
        if !data.is_empty() {
            c.rcv_nxt = c.rcv_nxt.wrapping_add(data.len() as u32);
            let d = data.to_vec();
            reply(self, c.snd_nxt, c.rcv_nxt, ACK | PSH, &d);
            c.snd_nxt = c.snd_nxt.wrapping_add(d.len() as u32);
        }
        if flags & FIN != 0 {
            c.rcv_nxt = c.rcv_nxt.wrapping_add(1);
            reply(self, c.snd_nxt, c.rcv_nxt, FIN | ACK, &[]);
            c.snd_nxt = c.snd_nxt.wrapping_add(1);
            c.state = TcpState::LastAck;
        }
        self.tcp.insert(sport, c);
    }
}
