//! The words of the log a Windows PC keeps, for whoever reads it to find out what went wrong there.

/// What Windows calls itself, as `winver` has it. The registry says 10 on a PC with 11.
pub fn windows_name(build: &str, revision: Option<u32>, version: Option<&str>) -> String {
    let name = match build.parse::<u32>() {
        Ok(22_000..) => "Windows 11",
        Ok(_) => "Windows 10",
        Err(_) => "Windows",
    };
    let version = version.map(|v| format!("{v}, ")).unwrap_or_default();
    let revision = revision.map(|r| format!(".{r}")).unwrap_or_default();
    format!("{name} ({version}build {build}{revision})")
}

/// The end of a long log, from the start of a line, so that it can't grow for ever and still has the last few launches.
pub fn newest(log: &str, most: usize) -> &str {
    let Some(cut) = log.len().checked_sub(most) else { return log };
    match log.as_bytes()[cut..].iter().position(|&b| b == b'\n') {
        Some(end) => &log[cut + end + 1..],
        None => "",
    }
}

/// The name of a file, without the folders, which have the user's own name in them.
pub fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// A panic's reason, without what could say where someone is: numbers with decimals, such as coordinates, and the
/// text Rust quotes when it was cut in the wrong place, such as a place's name.
pub fn without_places(reason: &str) -> String {
    let reason = reason.split_once(" `").filter(|(before, _)| before.ends_with(" of") || before.contains("byte index")).map_or(reason, |(before, _)| before);
    let is_number = |word: &str| word.contains('.') && word.trim_matches('.').parse::<f64>().is_ok();
    let parts = reason.split_inclusive(|c: char| !(c.is_ascii_digit() || c == '.'));
    let hidden = parts.map(|part| {
        let end = part.trim_end_matches(|c: char| !(c.is_ascii_digit() || c == '.')).len();
        let (word, after) = part.split_at(end);
        if is_number(word) && word.trim_matches('.').contains('.') { format!("#{after}") } else { part.to_owned() }
    });
    hidden.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_is_named_by_its_build() {
        assert_eq!(windows_name("26200", Some(7462), Some("25H2")), "Windows 11 (25H2, build 26200.7462)");
        assert_eq!(windows_name("19045", None, Some("22H2")), "Windows 10 (22H2, build 19045)");
        assert_eq!(windows_name("unknown", None, None), "Windows (build unknown)");
    }

    #[test]
    fn a_long_log_keeps_its_newest_whole_lines() {
        assert_eq!(newest("one\ntwo\n", 100), "one\ntwo\n");
        assert_eq!(newest("one\ntwo\nthree\n", 8), "three\n");
        assert_eq!(newest("caf\u{e9}\u{e9}\u{e9}\nnext\n", 7), "next\n", "it may cut a letter in two");
        assert_eq!(newest("a line that never ends", 5), "");
    }

    #[test]
    fn a_panic_is_written_down_without_anywhere_the_user_has_been() {
        assert_eq!(without_places("index out of bounds: the len is 3 but the index is 5."), "index out of bounds: the len is 3 but the index is 5.");
        assert_eq!(without_places("no answer for 35.4676,-97.5164"), "no answer for #,-#");
        let place = "Caf\u{e9} at Mum's";
        let cut = std::panic::catch_unwind(|| place[..4].len()).unwrap_err();
        let written = without_places(cut.downcast_ref::<String>().unwrap());
        assert!(!written.contains("Caf") && !written.contains("Mum") && written.contains("byte index 4"), "{written}");
    }

    #[test]
    fn a_file_is_named_without_the_folders_it_is_in() {
        assert_eq!(file_name(r"C:\Users\someone\Doppler\nvwgf2umx.dll"), "nvwgf2umx.dll");
        assert_eq!(file_name("doppler.exe"), "doppler.exe");
    }
}
