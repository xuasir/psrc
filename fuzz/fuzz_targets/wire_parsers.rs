#![no_main]
libfuzzer_sys::fuzz_target!(|data: &[u8]| psrc_protocol_fuzz::wire_parsers(data));
