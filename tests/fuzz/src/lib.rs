//! Reproducible random input for the tests in this crate.
//!
//! This is random mutation, not coverage-guided fuzzing: it needs no nightly
//! toolchain or extra dependency and runs with every `cargo test`, but it finds
//! less than a real fuzzer would. Set `OXIDE_FUZZ_ITERATIONS` to run longer and
//! `OXIDE_FUZZ_SEED` to change or repeat what is tried.

/// A small xorshift generator. Quality matters less than repeatability.
pub struct Random(u64);

impl Random {
    pub fn new(seed: u64) -> Self {
        // Any state but zero works.
        Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    pub fn number(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A number from 0 up to but not including `limit`, or 0 if that is zero.
    pub fn below(&mut self, limit: usize) -> usize {
        (self.number() % limit.max(1) as u64) as usize
    }

    pub fn chance(&mut self, one_in: usize) -> bool {
        self.below(one_in) == 0
    }

    pub fn pick<'a, T>(&mut self, from: &'a [T]) -> &'a T {
        &from[self.below(from.len())]
    }

    /// Damages `input` a few times over: cutting, repeating, inserting from
    /// `words` and overwriting bytes.
    pub fn mutate(&mut self, input: &mut Vec<u8>, words: &[&str]) {
        for _ in 0..=self.below(6) {
            let at = self.below(input.len() + 1);
            let end = (at + self.below(64)).min(input.len());
            match self.below(5) {
                0 => drop(input.drain(at..end)),
                1 => {
                    let copy = input[at..end].repeat(1 + self.below(8));
                    input.splice(at..at, copy);
                }
                2 => {
                    let word = *self.pick(words);
                    input.splice(at..at, word.bytes());
                }
                3 if at < input.len() => input[at] = self.number() as u8,
                _ => input.truncate(at.max(input.len() / 2)),
            }
        }
    }
}

fn setting(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.parse().ok()
}

/// Runs `case` with a new generator each time. A panic is reported with the
/// seed that repeats it.
pub fn run(name: &str, iterations: u64, mut case: impl FnMut(&mut Random)) {
    let iterations = setting("OXIDE_FUZZ_ITERATIONS").unwrap_or(iterations);
    let start = setting("OXIDE_FUZZ_SEED").unwrap_or(1);
    for seed in start..start.saturating_add(iterations) {
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            case(&mut Random::new(seed));
        }));
        if let Err(panic) = outcome {
            eprintln!("{name}: repeat with OXIDE_FUZZ_SEED={seed} OXIDE_FUZZ_ITERATIONS=1");
            std::panic::resume_unwind(panic);
        }
    }
}
