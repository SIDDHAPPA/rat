// ---- Checksums, for `import hashlib` and `import hmac` ----

/// The constants of SHA-512. SHA-256 uses the first halves of the first 64.
#[rustfmt::skip]
const RAT_SHA_K: [u64; 80] = [
    0x428a2f98d728ae22, 0x7137449123ef65cd, 0xb5c0fbcfec4d3b2f, 0xe9b5dba58189dbbc,
    0x3956c25bf348b538, 0x59f111f1b605d019, 0x923f82a4af194f9b, 0xab1c5ed5da6d8118,
    0xd807aa98a3030242, 0x12835b0145706fbe, 0x243185be4ee4b28c, 0x550c7dc3d5ffb4e2,
    0x72be5d74f27b896f, 0x80deb1fe3b1696b1, 0x9bdc06a725c71235, 0xc19bf174cf692694,
    0xe49b69c19ef14ad2, 0xefbe4786384f25e3, 0x0fc19dc68b8cd5b5, 0x240ca1cc77ac9c65,
    0x2de92c6f592b0275, 0x4a7484aa6ea6e483, 0x5cb0a9dcbd41fbd4, 0x76f988da831153b5,
    0x983e5152ee66dfab, 0xa831c66d2db43210, 0xb00327c898fb213f, 0xbf597fc7beef0ee4,
    0xc6e00bf33da88fc2, 0xd5a79147930aa725, 0x06ca6351e003826f, 0x142929670a0e6e70,
    0x27b70a8546d22ffc, 0x2e1b21385c26c926, 0x4d2c6dfc5ac42aed, 0x53380d139d95b3df,
    0x650a73548baf63de, 0x766a0abb3c77b2a8, 0x81c2c92e47edaee6, 0x92722c851482353b,
    0xa2bfe8a14cf10364, 0xa81a664bbc423001, 0xc24b8b70d0f89791, 0xc76c51a30654be30,
    0xd192e819d6ef5218, 0xd69906245565a910, 0xf40e35855771202a, 0x106aa07032bbd1b8,
    0x19a4c116b8d2d0c8, 0x1e376c085141ab53, 0x2748774cdf8eeb99, 0x34b0bcb5e19b48a8,
    0x391c0cb3c5c95a63, 0x4ed8aa4ae3418acb, 0x5b9cca4f7763e373, 0x682e6ff3d6b2b8a3,
    0x748f82ee5defb2fc, 0x78a5636f43172f60, 0x84c87814a1f0ab72, 0x8cc702081a6439ec,
    0x90befffa23631e28, 0xa4506cebde82bde9, 0xbef9a3f7b2c67915, 0xc67178f2e372532b,
    0xca273eceea26619c, 0xd186b8c721c0c207, 0xeada7dd6cde0eb1e, 0xf57d4f7fee6ed178,
    0x06f067aa72176fba, 0x0a637dc5a2c898a6, 0x113f9804bef90dae, 0x1b710b35131c471b,
    0x28db77f523047d84, 0x32caab7b40c72493, 0x3c9ebe0a15c9bebc, 0x431d67c49c100d4c,
    0x4cc5d4becb3e42b6, 0x597f299cfc657e2a, 0x5fcb6fab3ad6faec, 0x6c44198c4a475817,
];

#[rustfmt::skip]
const RAT_SHA256_K: [u32; 64] = {
    let mut k = [0; 64];
    let mut i = 0;
    while i < 64 {
        k[i] = (RAT_SHA_K[i] >> 32) as u32;
        i += 1;
    }
    k
};

#[rustfmt::skip]
const RAT_MD5_K: [u32; 64] = [
    0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501,
    0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
    0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8,
    0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
    0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70,
    0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
    0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
    0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
];

/// How SHA-512 starts, and then SHA-384. SHA-256 and SHA-224 use halves of these.
#[rustfmt::skip]
const RAT_SHA_START: [u64; 16] = [
    0x6a09e667f3bcc908, 0xbb67ae8584caa73b, 0x3c6ef372fe94f82b, 0xa54ff53a5f1d36f1,
    0x510e527fade682d1, 0x9b05688c2b3e6c1f, 0x1f83d9abfb41bd6b, 0x5be0cd19137e2179,
    0xcbbb9d5dc1059ed8, 0x629a292a367cd507, 0x9159015a3070dd17, 0x152fecd8f70e5939,
    0x67332667ffc00b31, 0x8eb44a8768581511, 0xdb0c2e0d64f98fa7, 0x47b5481dbefa4fa4,
];

/// The names, with the length of the result and of a block.
const RAT_HASHES: [(&str, usize, usize); 6] =
    [("md5", 16, 64), ("sha1", 20, 64), ("sha224", 28, 64), ("sha256", 32, 64), ("sha384", 48, 128), ("sha512", 64, 128)];

#[derive(Clone, Copy)]
struct RatChecksum {
    kind: usize,
    state: [u64; 8],
    total: u64,
    /// The data that doesn't fill a block yet: `total % block` bytes.
    rest: [u8; 128],
}

impl RatChecksum {
    fn new(name: &str) -> Self {
        let plain = name.to_ascii_lowercase().replace(['-', '_'], "");
        let Some(kind) = RAT_HASHES.iter().position(|(n, _, _)| *n == plain) else {
            rat_raise("ValueError", format!("unsupported hash type {}", name));
        };
        let mut state = [0; 8];
        for (i, s) in state.iter_mut().enumerate() {
            *s = match kind {
                0 | 1 => [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0, 0, 0, 0][i],
                2 => RAT_SHA_START[8 + i] & 0xffff_ffff,
                3 => RAT_SHA_START[i] >> 32,
                4 => RAT_SHA_START[8 + i],
                _ => RAT_SHA_START[i],
            };
        }
        Self { kind, state, total: 0, rest: [0; 128] }
    }

    fn block(&self) -> usize {
        RAT_HASHES[self.kind].2
    }

    fn update(&mut self, mut data: &[u8]) {
        let block = self.block();
        let used = self.total as usize % block;
        self.total += data.len() as u64;
        if used > 0 {
            let count = data.len().min(block - used);
            self.rest[used..used + count].copy_from_slice(&data[..count]);
            data = &data[count..];
            if used + count < block {
                return;
            }
            let rest = self.rest;
            self.blocks(&rest[..block]);
        }
        let whole = data.len() / block * block;
        self.blocks(&data[..whole]);
        self.rest[..data.len() - whole].copy_from_slice(&data[whole..]);
    }

    fn finish(mut self) -> Vec<u8> {
        let block = self.block();
        let bits = self.total as u128 * 8;
        let used = self.total as usize % block;
        let size = block / 8;
        let mut end = self.rest[..used].to_vec();
        end.push(0x80);
        while end.len() % block != block - size {
            end.push(0);
        }
        match self.kind {
            0 => end.extend((bits as u64).to_le_bytes()),
            _ => end.extend(&bits.to_be_bytes()[16 - size..]),
        }
        self.blocks(&end);
        let mut out: Vec<u8> = match self.kind {
            0 => self.state.iter().flat_map(|s| (*s as u32).to_le_bytes()).collect(),
            1..=3 => self.state.iter().flat_map(|s| (*s as u32).to_be_bytes()).collect(),
            _ => self.state.iter().flat_map(|s| s.to_be_bytes()).collect(),
        };
        out.truncate(RAT_HASHES[self.kind].1);
        out
    }

    /// Takes in whole blocks.
    fn blocks(&mut self, data: &[u8]) {
        if self.kind >= 4 {
            return rat_sha512(&mut self.state, data);
        }
        let mut small = self.state.map(|s| s as u32);
        match self.kind {
            0 => rat_md5(&mut small, data),
            1 => rat_sha1(&mut small, data),
            _ => rat_sha256(&mut small, data),
        }
        self.state = small.map(|s| s as u64);
    }
}

fn rat_md5(state: &mut [u32; 8], data: &[u8]) {
    const TURNS: [[u32; 4]; 4] = [[7, 12, 17, 22], [5, 9, 14, 20], [4, 11, 16, 23], [6, 10, 15, 21]];
    for block in data.chunks_exact(64) {
        let w: [u32; 16] = std::array::from_fn(|i| u32::from_le_bytes(block[4 * i..4 * i + 4].try_into().unwrap()));
        let [mut a, mut b, mut c, mut d, ..] = *state;
        macro_rules! turns {
            ($round:expr, $f:expr, $at:expr) => {
                for i in 0..16 {
                    let sum = a.wrapping_add($f(b, c, d)).wrapping_add(RAT_MD5_K[16 * $round + i]).wrapping_add(w[$at(i) % 16]);
                    (a, d, c, b) = (d, c, b, b.wrapping_add(sum.rotate_left(TURNS[$round][i % 4])));
                }
            };
        }
        turns!(0, |b: u32, c: u32, d: u32| d ^ (b & (c ^ d)), |i: usize| i);
        // The two halves never have the same bit, and adding them lets the computer do more at once.
        turns!(1, |b: u32, c: u32, d: u32| (b & d).wrapping_add(c & !d), |i: usize| 5 * i + 1);
        turns!(2, |b: u32, c: u32, d: u32| b ^ c ^ d, |i: usize| 3 * i + 5);
        turns!(3, |b: u32, c: u32, d: u32| c ^ (b | !d), |i: usize| 7 * i);
        for (s, x) in state.iter_mut().zip([a, b, c, d]) {
            *s = s.wrapping_add(x);
        }
    }
}

fn rat_sha1(state: &mut [u32; 8], data: &[u8]) {
    for block in data.chunks_exact(64) {
        let mut w: [u32; 16] = std::array::from_fn(|i| u32::from_be_bytes(block[4 * i..4 * i + 4].try_into().unwrap()));
        let [mut a, mut b, mut c, mut d, mut e, ..] = *state;
        macro_rules! turns {
            ($range:expr, $k:expr, $f:expr) => {
                for i in $range {
                    if i >= 16 {
                        w[i % 16] = (w[(i + 13) % 16] ^ w[(i + 8) % 16] ^ w[(i + 2) % 16] ^ w[i % 16]).rotate_left(1);
                    }
                    let sum = a.rotate_left(5).wrapping_add($f(b, c, d)).wrapping_add(e).wrapping_add($k).wrapping_add(w[i % 16]);
                    (e, d, c, b, a) = (d, c, b.rotate_left(30), a, sum);
                }
            };
        }
        turns!(0..20, 0x5a827999, |b: u32, c: u32, d: u32| d ^ (b & (c ^ d)));
        turns!(20..40, 0x6ed9eba1, |b: u32, c: u32, d: u32| b ^ c ^ d);
        turns!(40..60, 0x8f1bbcdc, |b: u32, c: u32, d: u32| (b & c).wrapping_add(d & (b ^ c)));
        turns!(60..80, 0xca62c1d6, |b: u32, c: u32, d: u32| b ^ c ^ d);
        for (s, x) in state.iter_mut().zip([a, b, c, d, e]) {
            *s = s.wrapping_add(x);
        }
    }
}

macro_rules! rat_sha2 {
    ($name:ident, $word:ty, $size:expr, $k:expr, $rounds:expr, $big0:expr, $big1:expr, $small0:expr, $small1:expr) => {
        fn $name(state: &mut [$word; 8], data: &[u8]) {
            let turn = |x: $word, by: [u32; 3]| x.rotate_right(by[0]) ^ x.rotate_right(by[1]) ^ x.rotate_right(by[2]);
            let shift = |x: $word, by: [u32; 3]| x.rotate_right(by[0]) ^ x.rotate_right(by[1]) ^ (x >> by[2]);
            for block in data.chunks_exact(16 * $size) {
                let mut w: [$word; 16] =
                    std::array::from_fn(|i| <$word>::from_be_bytes(block[$size * i..$size * (i + 1)].try_into().unwrap()));
                let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
                for i in 0..$rounds {
                    if i >= 16 {
                        let (near, far) = (shift(w[(i + 1) % 16], $small0), shift(w[(i + 14) % 16], $small1));
                        w[i % 16] = w[i % 16].wrapping_add(near).wrapping_add(w[(i + 9) % 16]).wrapping_add(far);
                    }
                    let one = h.wrapping_add(turn(e, $big1)).wrapping_add(g ^ (e & (f ^ g))).wrapping_add($k[i]).wrapping_add(w[i % 16]);
                    let two = turn(a, $big0).wrapping_add((a & b) ^ (c & (a ^ b)));
                    (h, g, f, e, d, c, b, a) = (g, f, e, d.wrapping_add(one), c, b, a, one.wrapping_add(two));
                }
                for (s, x) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
                    *s = s.wrapping_add(x);
                }
            }
        }
    };
}

rat_sha2!(rat_sha512, u64, 8, RAT_SHA_K, 80, [28, 34, 39], [14, 18, 41], [1, 8, 7], [19, 61, 6]);
rat_sha2!(rat_sha256_plain, u32, 4, RAT_SHA256_K, 64, [2, 13, 22], [6, 11, 25], [7, 18, 3], [17, 19, 10]);

fn rat_sha256(state: &mut [u32; 8], data: &[u8]) {
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("sha2") {
        return unsafe { rat_sha256_fast(state, data) };
    }
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("sha") && is_x86_feature_detected!("sse4.1") && is_x86_feature_detected!("ssse3") {
        return unsafe { rat_sha256_fast(state, data) };
    }
    rat_sha256_plain(state, data)
}

/// Uses what the processor has for this, which is several times faster.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,sha2")]
unsafe fn rat_sha256_fast(state: &mut [u32; 8], data: &[u8]) {
    use std::arch::aarch64::*;
    let mut abcd = vld1q_u32(state.as_ptr());
    let mut efgh = vld1q_u32(state.as_ptr().add(4));
    for block in data.chunks_exact(64) {
        let start = (abcd, efgh);
        let load = |i: usize| vreinterpretq_u32_u8(vrev32q_u8(vld1q_u8(block.as_ptr().add(16 * i))));
        let mut w = [load(0), load(1), load(2), load(3)];
        for i in 0..16 {
            let now = vaddq_u32(w[i % 4], vld1q_u32(RAT_SHA256_K.as_ptr().add(4 * i)));
            let before = abcd;
            abcd = vsha256hq_u32(abcd, efgh, now);
            efgh = vsha256h2q_u32(efgh, before, now);
            w[i % 4] = vsha256su1q_u32(vsha256su0q_u32(w[i % 4], w[(i + 1) % 4]), w[(i + 2) % 4], w[(i + 3) % 4]);
        }
        abcd = vaddq_u32(abcd, start.0);
        efgh = vaddq_u32(efgh, start.1);
    }
    vst1q_u32(state.as_mut_ptr(), abcd);
    vst1q_u32(state.as_mut_ptr().add(4), efgh);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sha,sse2,ssse3,sse4.1")]
unsafe fn rat_sha256_fast(state: &mut [u32; 8], data: &[u8]) {
    use std::arch::x86_64::*;
    let order = _mm_set_epi64x(0x0c0d0e0f08090a0b, 0x0405060700010203);
    let low = _mm_shuffle_epi32(_mm_loadu_si128(state.as_ptr().cast()), 0xb1);
    let high = _mm_shuffle_epi32(_mm_loadu_si128(state.as_ptr().add(4).cast()), 0x1b);
    let mut abef = _mm_alignr_epi8(low, high, 8);
    let mut cdgh = _mm_blend_epi16(high, low, 0xf0);
    for block in data.chunks_exact(64) {
        let start = (abef, cdgh);
        let load = |i: usize| _mm_shuffle_epi8(_mm_loadu_si128(block.as_ptr().add(16 * i).cast()), order);
        let mut w = [load(0), load(1), load(2), load(3)];
        for i in 0..16 {
            let now = _mm_add_epi32(w[i % 4], _mm_loadu_si128(RAT_SHA256_K.as_ptr().add(4 * i).cast()));
            cdgh = _mm_sha256rnds2_epu32(cdgh, abef, now);
            abef = _mm_sha256rnds2_epu32(abef, cdgh, _mm_shuffle_epi32(now, 0x0e));
            let (b, c, d) = (w[(i + 1) % 4], w[(i + 2) % 4], w[(i + 3) % 4]);
            w[i % 4] = _mm_sha256msg2_epu32(_mm_add_epi32(_mm_sha256msg1_epu32(w[i % 4], b), _mm_alignr_epi8(d, c, 4)), d);
        }
        abef = _mm_add_epi32(abef, start.0);
        cdgh = _mm_add_epi32(cdgh, start.1);
    }
    let low = _mm_shuffle_epi32(abef, 0x1b);
    let high = _mm_shuffle_epi32(cdgh, 0xb1);
    _mm_storeu_si128(state.as_mut_ptr().cast(), _mm_blend_epi16(low, high, 0xf0));
    _mm_storeu_si128(state.as_mut_ptr().add(4).cast(), _mm_alignr_epi8(high, low, 8));
}

// An object of `hashlib` keeps its state as `bytes`: the kind, `total`, `state` and `rest`.

fn rat_hash_pack(h: &RatChecksum) -> RatBytes {
    let mut out = vec![h.kind as u8];
    out.extend(h.total.to_le_bytes());
    out.extend(h.state.iter().flat_map(|s| s.to_le_bytes()));
    out.extend(&h.rest[..h.total as usize % h.block()]);
    rat_bytes(out)
}

fn rat_hash_unpack(data: &[u8]) -> RatChecksum {
    let word = |i: usize| u64::from_le_bytes(data[1 + 8 * i..9 + 8 * i].try_into().unwrap());
    let mut rest = [0; 128];
    rest[..data.len() - 73].copy_from_slice(&data[73..]);
    RatChecksum { kind: data[0] as usize, total: word(0), state: std::array::from_fn(|i| word(i + 1)), rest }
}

fn rat_hash_start(name: String) -> RatBytes {
    rat_hash_pack(&RatChecksum::new(&name))
}

/// The name, the length of the result and that of a block.
fn rat_hash_about(state: RatBytes) -> (String, i64, i64) {
    let (name, size, block) = RAT_HASHES[state[0] as usize];
    (name.to_string(), size as i64, block as i64)
}

fn rat_hash_update(state: RatBytes, data: RatBytes) -> RatBytes {
    let mut h = rat_hash_unpack(&state);
    h.update(&data);
    rat_hash_pack(&h)
}

fn rat_hash_finish(state: RatBytes) -> RatBytes {
    rat_bytes(rat_hash_unpack(&state).finish())
}

/// The two hashers of an HMAC, which have taken in the key.
fn rat_hmac(name: &str, key: &[u8]) -> [RatChecksum; 2] {
    let start = RatChecksum::new(name);
    let mut key = key.to_vec();
    if key.len() > start.block() {
        let mut h = start;
        h.update(&key);
        key = h.finish();
    }
    key.resize(start.block(), 0);
    [0x36, 0x5c].map(|with| {
        let mut h = start;
        h.update(&key.iter().map(|b| b ^ with).collect::<Vec<u8>>());
        h
    })
}

fn rat_hmac_start(name: String, key: RatBytes) -> (RatBytes, RatBytes) {
    let [inner, outer] = rat_hmac(&name, &key);
    (rat_hash_pack(&inner), rat_hash_pack(&outer))
}

/// `hashlib.pbkdf2_hmac`
fn rat_hash_pbkdf2(name: String, password: RatBytes, salt: RatBytes, rounds: i64, size: Option<i64>) -> RatBytes {
    let hmac = rat_hmac(&name, &password);
    if rounds < 1 {
        rat_raise("ValueError", "iteration value must be great than 0.".to_string());
    }
    let size = size.unwrap_or(RAT_HASHES[hmac[0].kind].1 as i64);
    if size < 1 {
        rat_raise("ValueError", "key length must be greater than 0.".to_string());
    }
    let run = |data: &[u8]| {
        let [mut inner, mut outer] = hmac;
        inner.update(data);
        outer.update(&inner.finish());
        outer.finish()
    };
    let mut out = Vec::new();
    for number in 1u32.. {
        let mut last = run(&[&salt[..], &number.to_be_bytes()].concat());
        let mut sum = last.clone();
        for _ in 1..rounds {
            last = run(&last);
            sum.iter_mut().zip(&last).for_each(|(s, x)| *s ^= x);
        }
        out.extend(sum);
        if out.len() as i64 >= size {
            break;
        }
    }
    out.truncate(size as usize);
    rat_bytes(out)
}

/// Compares in a time that doesn't show where the first difference is.
fn rat_hash_same(a: RatBytes, b: RatBytes) -> bool {
    a.len() == b.len() && std::hint::black_box(a.iter().zip(b.iter()).fold(0, |all, (x, y)| all | (x ^ y))) == 0
}
