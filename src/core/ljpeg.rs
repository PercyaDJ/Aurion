//! Lossless JPEG (ITU-T T.81, process 14, predictor 1): the compression of
//! the DNG format. Every sample comes back exactly as it was.
//!
//! Laid out as DNG converters do for a Bayer sensor: two components, the even
//! and the odd columns, so that a sample is predicted from the one before it
//! of the same colour.

use std::io::{Error, ErrorKind};

/// Samples of 16 bits, whatever the converter: DNG readers expect the
/// precision of `BitsPerSample`.
const PRECISION: u8 = 16;
/// Difference categories: 0 to 16.
const CATEGORIES: usize = 17;

fn bad(what: &str) -> Error {
    Error::new(ErrorKind::InvalidData, format!("RAW compressé illisible : {}", what))
}

/// Number of bits of a difference (taken modulo 2^16).
fn category(diff: i16) -> usize {
    (16 - diff.unsigned_abs().leading_zeros()) as usize
}

/// Call `f` with each difference, in the order of the file.
fn differences(px: &[u16], width: usize, mut f: impl FnMut(i16)) {
    let mut above = [1u16 << (PRECISION - 1); 2];
    for row in px.chunks_exact(width) {
        let mut last = above;
        for (i, pair) in row.as_chunks::<2>().0.iter().enumerate() {
            f(pair[0].wrapping_sub(last[0]) as i16);
            f(pair[1].wrapping_sub(last[1]) as i16);
            last = *pair;
            if i == 0 {
                above = *pair;
            }
        }
    }
}

/// Best code lengths of at most 16 bits (T.81, annex K.2): number of codes of
/// each length, then the categories by length.
fn huffman(counts: &[u64; CATEGORIES]) -> ([u8; 16], Vec<u8>) {
    // One more symbol keeps the code made only of ones unused
    let mut freq: Vec<u64> = counts.iter().copied().chain([1]).collect();
    let mut size = [0usize; CATEGORIES + 1];
    let mut group: Vec<Vec<usize>> = (0..=CATEGORIES).map(|i| vec![i]).collect();
    loop {
        // The two rarest groups; the highest symbol first when equal
        let mut order: Vec<usize> = (0..freq.len()).filter(|&i| freq[i] > 0).collect();
        if order.len() < 2 {
            break;
        }
        order.sort_by_key(|&i| (freq[i], std::cmp::Reverse(i)));
        let (a, b) = (order[0], order[1]);
        freq[b] += freq[a];
        freq[a] = 0;
        let moved = std::mem::take(&mut group[a]);
        group[b].extend(moved);
        group[b].iter().for_each(|&s| size[s] += 1);
    }
    let mut bits = [0i32; 33];
    size.iter().filter(|&&s| s > 0).for_each(|&s| bits[s] += 1);
    for i in (17..33).rev() {
        while bits[i] > 0 {
            let j = (1..i - 1).rev().find(|&j| bits[j] > 0).expect("a shorter code");
            bits[i] -= 2;
            bits[i - 1] += 1;
            bits[j + 1] += 2;
            bits[j] -= 1;
        }
    }
    let longest = (1..17).rev().find(|&i| bits[i] > 0).expect("at least one code");
    bits[longest] -= 1; // the extra symbol
    let mut symbols: Vec<u8> = (0..CATEGORIES as u8).filter(|&s| counts[s as usize] > 0).collect();
    symbols.sort_by_key(|&s| (size[s as usize], s));
    (std::array::from_fn(|i| bits[i + 1] as u8), symbols)
}

/// `(code, length)` of each symbol, in the order of the table.
fn codes(bits: &[u8]) -> Vec<(u32, u8)> {
    let mut code = 0u32;
    let mut out = Vec::new();
    for (i, &n) in bits.iter().enumerate() {
        for _ in 0..n {
            out.push((code, i as u8 + 1));
            code += 1;
        }
        code <<= 1;
    }
    out
}

/// Compress whole rows (even `width`).
pub fn encode(px: &[u16], width: usize) -> Vec<u8> {
    assert!(width >= 2 && width.is_multiple_of(2) && !px.is_empty() && px.len().is_multiple_of(width));
    let height = px.len() / width;
    let mut counts = [0u64; CATEGORIES];
    differences(px, width, |d| counts[category(d)] += 1);
    let (bits, symbols) = huffman(&counts);
    let mut code = [(0u32, 0u8); CATEGORIES];
    for (&s, c) in symbols.iter().zip(codes(&bits)) {
        code[s as usize] = c;
    }

    let mut out = Vec::with_capacity(px.len() * 5 / 4 + 64);
    out.extend([0xFF, 0xD8, 0xFF, 0xC4]);
    out.extend((19 + symbols.len() as u16).to_be_bytes());
    out.push(0);
    out.extend(bits);
    out.extend(&symbols);
    out.extend([0xFF, 0xC3, 0, 14, PRECISION]);
    out.extend((height as u16).to_be_bytes());
    out.extend((width as u16 / 2).to_be_bytes());
    out.extend([2, 0, 0x11, 0, 1, 0x11, 0]);
    out.extend([0xFF, 0xDA, 0, 10, 2, 0, 0, 1, 0, 1, 0, 0]);

    let (mut acc, mut held) = (0u64, 0u32);
    differences(px, width, |d| {
        let ssss = category(d) as u32;
        let (c, len) = code[ssss as usize];
        // Category 16 is the only value -32768: no bits after the code
        let extra = if ssss == 16 { 0 } else { ssss };
        let value = if d < 0 { (d as i32 - 1) as u32 } else { d as u32 } & ((1u32 << extra) - 1);
        acc = (acc << (len as u32 + extra)) | ((c as u64) << extra) | value as u64;
        held += len as u32 + extra;
        while held >= 8 {
            held -= 8;
            let b = (acc >> held) as u8;
            out.push(b);
            if b == 0xFF {
                out.push(0);
            }
        }
    });
    if held > 0 {
        let b = ((acc << (8 - held)) | ((1 << (8 - held)) - 1)) as u8;
        out.push(b);
        if b == 0xFF {
            out.push(0);
        }
    }
    out.extend([0xFF, 0xD9]);
    out
}

/// Decompress what [`encode`] wrote, into exactly `width` x `rows` samples.
pub fn decode(data: &[u8], width: usize, rows: usize) -> std::io::Result<Vec<u16>> {
    if width < 2 || !width.is_multiple_of(2) || !data.starts_with(&[0xFF, 0xD8]) {
        return Err(bad("début absent"));
    }
    let mut at = 2;
    // Code on 16 bits -> (category, length)
    let mut table: Vec<(u8, u8)> = Vec::new();
    let mut size_ok = false;
    loop {
        let head = data.get(at..at + 4).ok_or_else(|| bad("fichier coupé"))?;
        let len = u16::from_be_bytes([head[2], head[3]]) as usize;
        let body = data.get(at + 4..at + 2 + len.max(2)).ok_or_else(|| bad("fichier coupé"))?;
        at += 2 + len.max(2);
        match (head[0], head[1]) {
            (0xFF, 0xC4) if table.is_empty() && body.len() > 17 => {
                let (bits, symbols) = body[1..].split_at(16);
                let codes = codes(bits);
                if codes.len() != symbols.len() || symbols.iter().any(|&s| s > 16) {
                    return Err(bad("table"));
                }
                table = vec![(0, 0); 1 << 16];
                for (&s, (code, n)) in symbols.iter().zip(codes) {
                    let from = (code as usize) << (16 - n);
                    table.get_mut(from..from + (1 << (16 - n))).ok_or_else(|| bad("table"))?.fill((s, n));
                }
            }
            (0xFF, 0xC3) => {
                let want = [&[PRECISION][..], &(rows as u16).to_be_bytes(), &(width as u16 / 2).to_be_bytes(), &[2]].concat();
                size_ok = body.starts_with(&want);
            }
            (0xFF, 0xDA) => {
                if table.is_empty() || !size_ok || body.get(5) != Some(&1) {
                    return Err(bad("format inattendu"));
                }
                break;
            }
            (0xFF, _) => {}
            _ => return Err(bad("marqueur")),
        }
    }

    let mut out = vec![0u16; width * rows];
    let (mut acc, mut held, mut past) = (0u64, 0u32, 0u32);
    let mut above = [1u16 << (PRECISION - 1); 2];
    for row in out.chunks_exact_mut(width) {
        let mut last = above;
        for x in 0..width {
            while held <= 32 {
                let b = match data.get(at) {
                    Some(0xFF) if data.get(at + 1) == Some(&0) => {
                        at += 2;
                        0xFF
                    }
                    // End of the data: the bits held are still good
                    Some(0xFF) | None => {
                        past += 8;
                        0
                    }
                    Some(&b) => {
                        at += 1;
                        b
                    }
                };
                acc = (acc << 8) | b as u64;
                held += 8;
            }
            let (ssss, n) = table[(acc >> (held - 16)) as usize & 0xFFFF];
            if n == 0 || held < past {
                return Err(bad("données abîmées"));
            }
            held -= n as u32;
            let diff = match ssss {
                0 => 0,
                16 => 1 << 15,
                s => {
                    held -= s as u32;
                    let v = (acc >> held) as u32 & ((1 << s) - 1);
                    if v >> (s - 1) == 0 { (v as i32 - (1 << s) + 1) as u16 } else { v as u16 }
                }
            };
            last[x & 1] = last[x & 1].wrapping_add(diff);
            row[x] = last[x & 1];
        }
        above = [row[0], row[1]];
    }
    if held < past {
        return Err(bad("données coupées"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(n: usize, seed: u32, spread: u32) -> Vec<u16> {
        let mut r = seed;
        (0..n)
            .map(|_| {
                r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (800 + (r >> 8) % spread) as u16
            })
            .collect()
    }

    #[test]
    fn every_sample_comes_back() {
        let extremes: Vec<u16> = (0..64 * 8).map(|i| [0, 65_535, 32_768, 1, 32_767, 16_383][(i * i % 6) as usize]).collect();
        for px in [noise(64 * 9, 1, 60), noise(64 * 9, 7, 60_000), vec![5; 64], extremes, (0..64 * 40).map(|i| (i * 31) as u16).collect()] {
            let c = encode(&px, 64);
            assert!(c.ends_with(&[0xFF, 0xD9]));
            assert_eq!(decode(&c, 64, px.len() / 64).unwrap(), px);
        }
        assert_eq!(decode(&encode(&[3, 9], 2), 2, 1).unwrap(), [3, 9]);
    }

    #[test]
    fn rare_values_do_not_make_codes_too_long() {
        // Fibonacci counts: the deepest tree there is
        let mut f = [1u64; CATEGORIES];
        (2..CATEGORIES).for_each(|i| f[i] = f[i - 1] + f[i - 2]);
        let (bits, symbols) = huffman(&f);
        assert_eq!((bits.iter().map(|&b| b as usize).sum::<usize>(), symbols.len()), (CATEGORIES, CATEGORIES));
        assert!(codes(&bits).iter().all(|&(c, n)| c < (1 << n) - 1), "never only ones");
    }

    #[test]
    fn a_damaged_file_is_an_error_not_a_crash() {
        let px = noise(64 * 20, 3, 500);
        let good = encode(&px, 64);
        assert!(decode(&good, 64, 21).is_err(), "other size");
        for cut in 0..good.len() - 2 {
            assert!(decode(&good[..cut], 64, 20).is_err(), "cut at {}", cut);
        }
        for i in 0..good.len() {
            let mut broken = good.clone();
            broken[i] ^= 0x5A;
            let _ = decode(&broken, 64, 20);
        }
    }
}
