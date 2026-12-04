//! printf-family formatting and strtod for the Windows runtime, done on the
//! host. Arguments are read from a Windows x64 `va_list`: a pointer to
//! consecutive 8-byte slots (doubles are stored as 8-byte doubles).
//! `long` is 32 bits on Windows; `ll`, `I64`, `z`, `j` and `t` are 64.

type Read<'a> = &'a dyn Fn(u64, usize) -> Option<Vec<u8>>;

fn cstr(read: Read, mut a: u64, max: usize) -> Vec<u8> {
    let mut out = Vec::new();
    while out.len() < max {
        let n = (4096 - (a & 0xfff) as usize).min(max - out.len());
        let Some(chunk) = read(a, n) else { break };
        if let Some(z) = chunk.iter().position(|&b| b == 0) {
            out.extend_from_slice(&chunk[..z]);
            break;
        }
        out.extend_from_slice(&chunk);
        a += n as u64;
    }
    out
}

fn wstr(read: Read, mut a: u64, max: usize) -> Vec<u8> {
    let mut units = Vec::new();
    while units.len() < max {
        let Some(b) = read(a, 2) else { break };
        let u = u16::from_le_bytes([b[0], b[1]]);
        if u == 0 {
            break;
        }
        units.push(u);
        a += 2;
    }
    String::from_utf16_lossy(&units).into_bytes()
}

#[derive(Default)]
struct Spec {
    left: bool,
    plus: bool,
    space: bool,
    alt: bool,
    zero: bool,
    width: usize,
    prec: Option<usize>,
}

fn pad(out: &mut Vec<u8>, s: &Spec, sign: &str, body: &[u8], zero_ok: bool) {
    let len = sign.len() + body.len();
    let fill = s.width.saturating_sub(len);
    if s.left {
        out.extend_from_slice(sign.as_bytes());
        out.extend_from_slice(body);
        out.extend(std::iter::repeat(b' ').take(fill));
    } else if s.zero && zero_ok {
        out.extend_from_slice(sign.as_bytes());
        out.extend(std::iter::repeat(b'0').take(fill));
        out.extend_from_slice(body);
    } else {
        out.extend(std::iter::repeat(b' ').take(fill));
        out.extend_from_slice(sign.as_bytes());
        out.extend_from_slice(body);
    }
}

/// C-style %e body for |x|: d.ddde+XX
fn exp_form(x: f64, prec: usize, upper: bool) -> String {
    let s = format!("{:.*e}", prec, x);
    let (m, e) = s.split_once('e').unwrap();
    let e: i32 = e.parse().unwrap();
    let r = format!("{m}e{}{:02}", if e < 0 { '-' } else { '+' }, e.abs());
    if upper { r.to_uppercase() } else { r }
}

fn strip_zeros(s: String) -> String {
    let (m, e) = match s.find(['e', 'E']) {
        Some(i) => (s[..i].to_string(), s[i..].to_string()),
        None => (s, String::new()),
    };
    let m = if m.contains('.') { m.trim_end_matches('0').trim_end_matches('.').to_string() } else { m };
    m + &e
}

fn float(out: &mut Vec<u8>, s: &Spec, conv: u8, x: f64) {
    let upper = conv.is_ascii_uppercase();
    let sign = if x.is_sign_negative() { "-" } else if s.plus { "+" } else if s.space { " " } else { "" };
    let a = x.abs();
    if !a.is_finite() {
        let t = if a.is_nan() { "nan" } else { "inf" };
        let t = if upper { t.to_uppercase() } else { t.to_string() };
        return pad(out, s, sign, t.as_bytes(), false);
    }
    let prec = s.prec.unwrap_or(6);
    let mut body = match conv.to_ascii_lowercase() {
        b'f' => format!("{:.*}", prec, a),
        b'e' | b'a' => exp_form(a, prec, upper),
        _ => {
            let p = prec.max(1);
            let x_exp = if a == 0.0 {
                0
            } else {
                let e = exp_form(a, p - 1, false);
                e[e.find('e').unwrap() + 1..].parse::<i32>().unwrap()
            };
            let t = if (p as i32) > x_exp && x_exp >= -4 {
                format!("{:.*}", (p as i32 - 1 - x_exp) as usize, a)
            } else {
                exp_form(a, p - 1, upper)
            };
            if s.alt { t } else { strip_zeros(t) }
        }
    };
    if s.alt && !body.contains('.') && !body.contains(['e', 'E']) {
        body.push('.');
    }
    pad(out, s, sign, body.as_bytes(), true);
}

/// Format `fmt` (guest address) with arguments from the va_list at `va`.
pub fn format(read: Read, fmt: u64, va: u64) -> Vec<u8> {
    let f = cstr(read, fmt, 1 << 16);
    let mut out = Vec::new();
    let mut argi = 0u64;
    let mut next = || {
        let v = read(va + argi * 8, 8).map(|b| u64::from_le_bytes(b.try_into().unwrap())).unwrap_or(0);
        argi += 1;
        v
    };
    let mut i = 0;
    while i < f.len() {
        if f[i] != b'%' {
            out.push(f[i]);
            i += 1;
            continue;
        }
        i += 1;
        let mut s = Spec::default();
        while i < f.len() {
            match f[i] {
                b'-' => s.left = true,
                b'+' => s.plus = true,
                b' ' => s.space = true,
                b'#' => s.alt = true,
                b'0' => s.zero = true,
                _ => break,
            }
            i += 1;
        }
        if f.get(i) == Some(&b'*') {
            let w = next() as u32 as i32;
            if w < 0 {
                s.left = true;
            }
            s.width = w.unsigned_abs() as usize;
            i += 1;
        } else {
            while let Some(d @ b'0'..=b'9') = f.get(i) {
                s.width = s.width * 10 + (d - b'0') as usize;
                i += 1;
            }
        }
        if f.get(i) == Some(&b'.') {
            i += 1;
            let mut p = 0usize;
            if f.get(i) == Some(&b'*') {
                let v = next() as u32 as i32;
                i += 1;
                s.prec = if v < 0 { None } else { Some(v as usize) };
            } else {
                while let Some(d @ b'0'..=b'9') = f.get(i) {
                    p = p * 10 + (d - b'0') as usize;
                    i += 1;
                }
                s.prec = Some(p);
            }
        }
        // length
        let mut bits = 32;
        let mut wide = false;
        loop {
            match f.get(i) {
                Some(b'h') => {
                    bits = if bits == 16 { 8 } else { 16 };
                    i += 1;
                }
                Some(b'l') => {
                    bits = if wide { 64 } else { 32 };
                    wide = true;
                    i += 1;
                }
                Some(b'L') | Some(b'q') => {
                    bits = 64;
                    i += 1;
                }
                Some(b'z') | Some(b'j') | Some(b't') => {
                    bits = 64;
                    i += 1;
                }
                Some(b'w') => {
                    wide = true;
                    i += 1;
                }
                Some(b'I') => {
                    if f.get(i + 1..i + 3) == Some(b"64") {
                        bits = 64;
                        i += 3;
                    } else if f.get(i + 1..i + 3) == Some(b"32") {
                        bits = 32;
                        i += 3;
                    } else {
                        bits = 64;
                        i += 1;
                    }
                }
                _ => break,
            }
        }
        let Some(&conv) = f.get(i) else { break };
        i += 1;
        match conv {
            b'%' => out.push(b'%'),
            b'd' | b'i' => {
                let raw = next();
                let v: i64 = match bits {
                    8 => raw as i8 as i64,
                    16 => raw as i16 as i64,
                    32 => raw as i32 as i64,
                    _ => raw as i64,
                };
                let mut digits = v.unsigned_abs().to_string();
                if let Some(p) = s.prec {
                    if p == 0 && v == 0 {
                        digits.clear();
                    }
                    while digits.len() < p {
                        digits.insert(0, '0');
                    }
                }
                let sign = if v < 0 { "-" } else if s.plus { "+" } else if s.space { " " } else { "" };
                pad(&mut out, &s, sign, digits.as_bytes(), s.prec.is_none());
            }
            b'u' | b'x' | b'X' | b'o' | b'p' => {
                let raw = next();
                let v = if conv == b'p' {
                    raw
                } else {
                    match bits {
                        8 => raw as u8 as u64,
                        16 => raw as u16 as u64,
                        32 => raw as u32 as u64,
                        _ => raw,
                    }
                };
                let mut digits = match conv {
                    b'u' => v.to_string(),
                    b'x' => format!("{v:x}"),
                    b'X' => format!("{v:X}"),
                    b'o' => format!("{v:o}"),
                    _ => format!("{v:016X}"),
                };
                if let Some(p) = s.prec {
                    if p == 0 && v == 0 {
                        digits.clear();
                    }
                    while digits.len() < p {
                        digits.insert(0, '0');
                    }
                }
                let prefix = match conv {
                    b'x' if s.alt && v != 0 => "0x",
                    b'X' if s.alt && v != 0 => "0X",
                    b'o' if s.alt && !digits.starts_with('0') => "0",
                    _ => "",
                };
                pad(&mut out, &s, prefix, digits.as_bytes(), s.prec.is_none());
            }
            b'c' | b'C' => {
                let v = next();
                let ch = if wide || conv == b'C' {
                    char::from_u32(v as u16 as u32).unwrap_or('?').to_string().into_bytes()
                } else {
                    vec![v as u8]
                };
                pad(&mut out, &s, "", &ch, false);
            }
            b's' | b'S' => {
                let p = next();
                let max = s.prec.unwrap_or(1 << 20);
                let mut t = if p == 0 {
                    b"(null)".to_vec()
                } else if wide || conv == b'S' {
                    wstr(read, p, max)
                } else {
                    cstr(read, p, max)
                };
                t.truncate(max);
                pad(&mut out, &s, "", &t, false);
            }
            b'f' | b'F' | b'e' | b'E' | b'g' | b'G' | b'a' | b'A' => float(&mut out, &s, conv, f64::from_bits(next())),
            b'n' => {
                next();
            }
            _ => {
                out.push(b'%');
                out.push(conv);
            }
        }
    }
    out
}

/// Parse a decimal floating-point number the way C's strtod does.
/// Returns the value and the number of bytes used (0 if none).
pub fn strtod(s: &[u8]) -> (f64, usize) {
    let mut i = 0;
    while i < s.len() && s[i].is_ascii_whitespace() {
        i += 1;
    }
    let start = i;
    if i < s.len() && (s[i] == b'+' || s[i] == b'-') {
        i += 1;
    }
    let lower: Vec<u8> = s[i..].iter().take(8).map(|c| c.to_ascii_lowercase()).collect();
    for (word, v) in [(&b"infinity"[..], f64::INFINITY), (b"inf", f64::INFINITY), (b"nan", f64::NAN)] {
        if lower.starts_with(word) {
            let neg = s[start] == b'-';
            return (if neg { -v } else { v }, i + word.len());
        }
    }
    let digits_start = i;
    while i < s.len() && s[i].is_ascii_digit() {
        i += 1;
    }
    let mut n = i - digits_start;
    if i < s.len() && s[i] == b'.' {
        i += 1;
        let f0 = i;
        while i < s.len() && s[i].is_ascii_digit() {
            i += 1;
        }
        n += i - f0;
    }
    if n == 0 {
        return (0.0, 0);
    }
    if i < s.len() && (s[i] == b'e' || s[i] == b'E') {
        let mut j = i + 1;
        if j < s.len() && (s[j] == b'+' || s[j] == b'-') {
            j += 1;
        }
        let e0 = j;
        while j < s.len() && s[j].is_ascii_digit() {
            j += 1;
        }
        if j > e0 {
            i = j;
        }
    }
    let text = std::str::from_utf8(&s[start..i]).unwrap_or("0");
    let text = if text.ends_with('.') { &text[..text.len() - 1] } else { text };
    (text.parse::<f64>().unwrap_or(0.0), i)
}
