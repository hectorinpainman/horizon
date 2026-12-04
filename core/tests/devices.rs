//! Milestone 4 device tests: HorizonGPU command processing and software
//! renderer, and the virtual network (checksums, ARP, ICMP, UDP, TCP state,
//! refusal of traffic no browser can carry).

use horizon_core::gpu::*;
use horizon_core::net::*;
use std::collections::HashMap;

// ------------------------------------------------------------------ GPU

/// Guest memory for tests: address -> bytes.
struct Mem(HashMap<u64, Vec<u8>>);
impl Mem {
    fn read(&self, a: u64, n: usize) -> Option<Vec<u8>> {
        self.0.get(&a).filter(|d| d.len() >= n).map(|d| d[..n].to_vec())
    }
}

fn fx(v: f32) -> u32 {
    (v * 65536.0) as i32 as u32
}

fn vtx(x: f32, y: f32, z: f32, u: f32, v: f32, rgba: u32) -> Vec<u8> {
    [fx(x), fx(y), fx(z), fx(u), fx(v), rgba].iter().flat_map(|w| w.to_le_bytes()).collect()
}

const IDENTITY: [f32; 16] = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.];

/// A quad covering x0..x1, y0..y1 at depth z, as buffers at `base`.
fn quad(mem: &mut Mem, base: u64, (x0, y0, x1, y1): (f32, f32, f32, f32), z: f32, rgba: u32) {
    let mut vb = vtx(x0, y0, z, 0., 1., rgba);
    vb.extend(vtx(x1, y0, z, 1., 1., rgba));
    vb.extend(vtx(x1, y1, z, 1., 0., rgba));
    vb.extend(vtx(x0, y1, z, 0., 0., rgba));
    mem.0.insert(base, vb);
    mem.0.insert(base + 0x1000, [0u16, 1, 2, 0, 2, 3].iter().flat_map(|i| i.to_le_bytes()).collect());
}

fn cmds(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

fn draw(vb: u32, ib: u32, tex: u32, m: &[f32; 16]) -> Vec<u32> {
    let mut w = vec![4, vb, ib, 6, tex];
    w.extend(m.iter().map(|&f| fx(f)));
    w
}

fn px(img: &[u8], w: usize, x: usize, y: usize) -> [u8; 4] {
    let o = (y * w + x) * 4;
    [img[o], img[o + 1], img[o + 2], img[o + 3]]
}

fn run(g: &mut Gpu, mem: &Mem, words: &[u32]) -> u32 {
    g.submit(&cmds(words), &mut |a, n| mem.read(a, n))
}

#[test]
fn clear_and_present() {
    let mut g = Gpu::default();
    let mem = Mem(HashMap::new());
    assert_eq!(run(&mut g, &mem, &[3, 0xff20_4080]), ERR_NONE);
    assert!(g.frame.is_empty(), "nothing is visible before present");
    run(&mut g, &mem, &[5]);
    let img = g.render(16, 8);
    assert!(img.chunks(4).all(|p| p == [0x80, 0x40, 0x20, 0xff]));
    assert_eq!(g.frames, 1);
}

#[test]
fn full_screen_quad() {
    let mut g = Gpu::default();
    let mut mem = Mem(HashMap::new());
    quad(&mut mem, 0x10000, (-1., -1., 1., 1.), 0.5, 0xff00_00ff);
    let mut w = vec![1, 1, 96, 0x10000, 0, 1, 2, 12, 0x11000, 0, 3, 0];
    w.extend(draw(1, 2, 0, &IDENTITY));
    w.push(5);
    assert_eq!(run(&mut g, &mem, &w), ERR_NONE);
    let img = g.render(64, 48);
    assert!(img.chunks(4).all(|p| p == [0xff, 0, 0, 0xff]), "every pixel red");
}

#[test]
fn texture_and_orientation() {
    // 2x2 texture: red, green / blue, white. v = 0 is the top row.
    let mut g = Gpu::default();
    let mut mem = Mem(HashMap::new());
    quad(&mut mem, 0x10000, (-1., -1., 1., 1.), 0.5, 0xffff_ffff);
    mem.0.insert(0x20000, cmds(&[0xff00_00ff, 0xff00_ff00, 0xffff_0000, 0xffff_ffff]));
    let mut w = vec![1, 1, 96, 0x10000, 0, 1, 2, 12, 0x11000, 0, 2, 7, 2, 2, 0x20000, 0, 3, 0];
    w.extend(draw(1, 2, 7, &IDENTITY));
    w.push(5);
    assert_eq!(run(&mut g, &mem, &w), ERR_NONE);
    let img = g.render(40, 40);
    assert_eq!(px(&img, 40, 5, 5), [0xff, 0, 0, 0xff], "top left red");
    assert_eq!(px(&img, 40, 35, 5), [0, 0xff, 0, 0xff], "top right green");
    assert_eq!(px(&img, 40, 5, 35), [0, 0, 0xff, 0xff], "bottom left blue");
    assert_eq!(px(&img, 40, 35, 35), [0xff; 4], "bottom right white");
}

#[test]
fn depth_test_keeps_nearest() {
    let mut g = Gpu::default();
    let mut mem = Mem(HashMap::new());
    quad(&mut mem, 0x10000, (-1., -1., 1., 1.), 0.3, 0xff00_ff00); // near, green
    quad(&mut mem, 0x30000, (-0.5, -0.5, 1., 1.), 0.6, 0xff00_00ff); // far, red, drawn last
    let mut w = vec![1, 1, 96, 0x10000, 0, 1, 2, 12, 0x11000, 0, 1, 3, 96, 0x30000, 0, 1, 4, 12, 0x31000, 0, 3, 0];
    w.extend(draw(1, 2, 0, &IDENTITY));
    w.extend(draw(3, 4, 0, &IDENTITY));
    w.push(5);
    run(&mut g, &mem, &w);
    let img = g.render(32, 32);
    assert!(img.chunks(4).all(|p| p == [0, 0xff, 0, 0xff]), "the far quad is hidden");
}

#[test]
fn perspective_projection() {
    // a quad at z = 2 seen through a perspective matrix covers the middle
    let f = 1.0f32; // 90 degree field of view
    let (n, fr) = (0.5f32, 10.0f32);
    let p = [f, 0., 0., 0., 0., f, 0., 0., 0., 0., fr / (fr - n), -n * fr / (fr - n), 0., 0., 1., 0.];
    let mut g = Gpu::default();
    let mut mem = Mem(HashMap::new());
    quad(&mut mem, 0x10000, (-1., -1., 1., 1.), 2.0, 0xffff_ffff);
    let mut w = vec![1, 1, 96, 0x10000, 0, 1, 2, 12, 0x11000, 0, 3, 0];
    w.extend(draw(1, 2, 0, &p));
    w.push(5);
    run(&mut g, &mem, &w);
    let img = g.render(100, 100);
    // the quad spans -0.5..0.5 in NDC: pixels 25..75
    assert_eq!(px(&img, 100, 50, 50), [0xff; 4]);
    assert_eq!(px(&img, 100, 26, 26), [0xff; 4]);
    assert_eq!(px(&img, 100, 23, 50), [0, 0, 0, 0]);
    assert_eq!(px(&img, 100, 77, 50), [0, 0, 0, 0]);
}

#[test]
fn gpu_errors() {
    let mut g = Gpu::default();
    let mem = Mem(HashMap::new());
    assert_eq!(run(&mut g, &mem, &[99]), ERR_BAD_COMMAND);
    assert_eq!(run(&mut g, &mem, &[2, 1, 4096, 4, 0, 0]), ERR_TOO_LARGE);
    assert_eq!(run(&mut g, &mem, &[1, 1, 64, 0xdead_0000, 0]), ERR_BAD_ADDRESS);
    assert_eq!(run(&mut g, &mem, &[4, 1, 2]), ERR_BAD_COMMAND, "truncated draw");
    // drawing with missing buffers is skipped by the renderer, not a crash
    let mut w = draw(40, 41, 0, &IDENTITY);
    w.push(5);
    assert_eq!(run(&mut g, &mem, &w), ERR_NONE);
    g.render(8, 8);
}

// ------------------------------------------------------------------ network

fn ip_ok(frame: &[u8]) -> bool {
    let p = &frame[14..];
    let ihl = ((p[0] & 15) * 4) as usize;
    if checksum(&p[..ihl], 0) != 0 {
        return false;
    }
    let len = u16::from_be_bytes([p[2], p[3]]) as usize;
    let body = &p[ihl..len];
    match p[9] {
        1 => checksum(body, 0) == 0,
        proto => checksum(body, pseudo(&p[12..16], &p[16..20], proto, body.len())) == 0,
    }
}

fn send(n: &mut Net, ip: Vec<u8>) -> Vec<Vec<u8>> {
    n.handle(&ethernet(GW_MAC, GUEST_MAC, 0x0800, &ip));
    n.rx.drain(..).collect()
}

#[test]
fn checksum_matches_rfc1071_example() {
    // RFC 1071 section 3 example: sum of these words is 0xddf2, checksum 0x220d
    assert_eq!(checksum(&[0x00, 0x01, 0xf2, 0x03, 0xf4, 0xf5, 0xf6, 0xf7], 0), 0x220d);
}

#[test]
fn arp_for_gateway() {
    let mut n = Net::default();
    let mut a = vec![0, 1, 8, 0, 6, 4, 0, 1];
    a.extend(GUEST_MAC);
    a.extend(GUEST_IP);
    a.extend([0; 6]);
    a.extend(GW_IP);
    n.handle(&ethernet([0xff; 6], GUEST_MAC, 0x0806, &a));
    let r = n.rx.pop_front().expect("reply");
    assert_eq!(&r[0..6], &GUEST_MAC);
    assert_eq!(&r[22..28], &GW_MAC, "sender hardware address");
    assert_eq!(&r[28..32], &GW_IP);
}

#[test]
fn ping_gateway() {
    let mut n = Net::default();
    let mut icmp = vec![8, 0, 0, 0, 0x12, 0x34, 0, 1];
    icmp.extend(b"horizon ping");
    let c = checksum(&icmp, 0);
    icmp[2..4].copy_from_slice(&c.to_be_bytes());
    let r = send(&mut n, ipv4(GUEST_IP, GW_IP, 1, &icmp));
    assert_eq!(r.len(), 1);
    assert!(ip_ok(&r[0]));
    assert_eq!(r[0][34], 0, "echo reply");
    assert_eq!(&r[0][42..], b"horizon ping");
}

#[test]
fn udp_echo_and_checksums() {
    let mut n = Net::default();
    let r = send(&mut n, udp(GUEST_IP, GW_IP, 5555, ECHO_PORT, b"hello over UDP"));
    assert_eq!(r.len(), 1);
    assert!(ip_ok(&r[0]));
    assert_eq!(&r[0][34..36], &ECHO_PORT.to_be_bytes());
    assert_eq!(&r[0][36..38], &5555u16.to_be_bytes());
    assert_eq!(&r[0][42..], b"hello over UDP");

    // corrupt the UDP payload: dropped and counted
    let mut bad = udp(GUEST_IP, GW_IP, 5555, ECHO_PORT, b"hello");
    *bad.last_mut().unwrap() ^= 1;
    assert!(send(&mut n, bad).is_empty());
    // corrupt the IP header
    let mut bad = udp(GUEST_IP, GW_IP, 5555, ECHO_PORT, b"hello");
    bad[8] ^= 1;
    assert!(send(&mut n, bad).is_empty());
    assert_eq!(n.stats.bad_checksum, 2);

    // closed UDP port: ICMP port unreachable
    let r = send(&mut n, udp(GUEST_IP, GW_IP, 5555, 9, b"x"));
    assert!(ip_ok(&r[0]));
    assert_eq!((r[0][34], r[0][35]), (3, 3));
}

fn tcp_reply(r: &[Vec<u8>]) -> (u32, u32, u8, Vec<u8>) {
    assert_eq!(r.len(), 1, "one reply");
    assert!(ip_ok(&r[0]), "reply checksums");
    let t = &r[0][34..];
    let seq = u32::from_be_bytes(t[4..8].try_into().unwrap());
    let ack = u32::from_be_bytes(t[8..12].try_into().unwrap());
    (seq, ack, t[13], t[20..].to_vec())
}

#[test]
fn tcp_echo_connection_lifecycle() {
    let mut n = Net::default();
    let port = 40000;
    let seg = |n: &mut Net, seq, ack, fl, d: &[u8]| send(n, tcp(GUEST_IP, GW_IP, port, ECHO_PORT, seq, ack, fl, d));

    // handshake
    let (srv, ack, fl, _) = tcp_reply(&seg(&mut n, 1000, 0, SYN, b""));
    assert_eq!((fl, ack), (SYN | ACK, 1001));
    assert_eq!(n.tcp[&port].state, TcpState::SynReceived);
    assert!(seg(&mut n, 1001, srv + 1, ACK, b"").is_empty());
    assert_eq!(n.tcp[&port].state, TcpState::Established);

    // data is echoed
    let (s, a, fl, d) = tcp_reply(&seg(&mut n, 1001, srv + 1, ACK | PSH, b"hello TCP"));
    assert_eq!((s, a, d.as_slice()), (srv + 1, 1010, &b"hello TCP"[..]));
    assert_eq!(fl & ACK, ACK);

    // out-of-order segment: duplicate ACK, nothing delivered
    let (_, a, _, d) = tcp_reply(&seg(&mut n, 5000, srv + 10, ACK, b"junk"));
    assert_eq!((a, d.len()), (1010, 0));

    // close
    let (s, a, fl, _) = tcp_reply(&seg(&mut n, 1010, srv + 10, FIN | ACK, b""));
    assert_eq!((s, a, fl), (srv + 10, 1011, FIN | ACK));
    assert_eq!(n.tcp[&port].state, TcpState::LastAck);
    assert!(seg(&mut n, 1011, srv + 11, ACK, b"").is_empty());
    assert!(!n.tcp.contains_key(&port), "connection closed");
}

#[test]
fn tcp_closed_port_resets() {
    let mut n = Net::default();
    let r = send(&mut n, tcp(GUEST_IP, GW_IP, 40001, 80, 77, 0, SYN, b""));
    let (_, ack, fl, _) = tcp_reply(&r);
    assert_eq!((fl & RST, ack), (RST, 78));
}

#[test]
fn outside_traffic_is_refused_with_a_reason() {
    let mut n = Net::default();
    let r = send(&mut n, udp(GUEST_IP, [8, 8, 8, 8], 5000, 53, b"dns?"));
    assert!(ip_ok(&r[0]));
    assert_eq!((r[0][34], r[0][35]), (3, 13), "communication administratively prohibited");
    assert_eq!(n.stats.blocked, 1);
    assert!(n.log.last().unwrap().contains("cannot send raw UDP"));
    let r = send(&mut n, tcp(GUEST_IP, [1, 1, 1, 1], 5001, 443, 1, 0, SYN, b""));
    assert_eq!((r[0][34], r[0][35]), (3, 13));
    assert_eq!(n.stats.blocked, 2);
}
