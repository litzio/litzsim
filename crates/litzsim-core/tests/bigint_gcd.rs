use num_bigint::{BigInt, BigUint, Sign};
use num_integer::Integer;
use num_traits::{One, Zero};

fn binary_gcd(mut a: BigUint, mut b: BigUint) -> BigUint {
    if a.is_zero() {
        return b;
    }
    if b.is_zero() {
        return a;
    }
    let common_twos = a.trailing_zeros().unwrap().min(b.trailing_zeros().unwrap());
    b >>= b.trailing_zeros().unwrap();
    while !a.is_zero() {
        a >>= a.trailing_zeros().unwrap();
        if b > a {
            std::mem::swap(&mut a, &mut b);
        }
        a -= &b;
    }
    b << common_twos
}

fn check(a: &BigUint, b: &BigUint) {
    let expected = binary_gcd(a.clone(), b.clone());
    assert_eq!(a.gcd(b), expected, "unsigned operands {a:x}, {b:x}");
    assert_eq!(b.gcd(a), expected);
    let a = BigInt::from_biguint(Sign::Minus, a.clone());
    let b = BigInt::from_biguint(Sign::Plus, b.clone());
    let expected = BigInt::from(expected);
    assert_eq!(a.gcd(&b), expected);
    assert_eq!((-b).gcd(&a), expected);
}

#[test]
fn gcd_matches_binary_on_boundary_operands() {
    let one = BigUint::one();
    let edges = [
        BigUint::zero(),
        one.clone(),
        BigUint::from(6u32),
        BigUint::from(u64::MAX),
        &one << 64u32,
        (&one << 64u32) + &one,
        BigUint::from(u128::MAX),
        &one << 128u32,
        (&one << 129u32) - &one,
        (&one << 4096u32) + (&one << 391u32) + &one,
        &one << 8192u32,
    ];
    for a in &edges {
        for b in &edges {
            check(a, b);
        }
    }
    let common = (&one << 8192u32) + (&one << 512u32) + one;
    check(&(&common * 65_537u32), &(&common * 65_539u32));

    // Consecutive Fibonacci numbers produce a long run of small quotients.
    let (mut a, mut b) = (BigUint::one(), BigUint::one());
    for _ in 0..2048 {
        (a, b) = (&a + &b, a);
    }
    check(&a, &b);
}

struct SplitMix64(u64);

impl SplitMix64 {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut x = self.0;
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^ (x >> 31)
    }

    fn integer(&mut self, words: usize) -> BigUint {
        let bytes: Vec<_> = (0..words).flat_map(|_| self.next().to_le_bytes()).collect();
        BigUint::from_bytes_le(&bytes)
    }
}

#[test]
fn gcd_matches_binary_with_fixed_seed() {
    let mut rng = SplitMix64(0x316a_7c03_7b09_17d5);
    let sizes = [0, 1, 2, 3, 4, 8, 16, 32, 64];
    for _ in 0..512 {
        let a_words = sizes[(rng.next() % sizes.len() as u64) as usize];
        let b_words = sizes[(rng.next() % sizes.len() as u64) as usize];
        let a = rng.integer(a_words);
        let b = rng.integer(b_words);
        check(&a, &b);
        let common_words = 1 + (rng.next() % 24) as usize;
        let common = rng.integer(common_words);
        check(&(&a * &common), &(&b * &common));
        check(&a, &(&a + &b));
    }
}
