//! Differential fuzz target: replay arbitrary operation sequences against the
//! monolith and the split-contract spike and abort on any result, error-code,
//! event-stream or read mismatch.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    folder_differential::check_bytes(data);
});
