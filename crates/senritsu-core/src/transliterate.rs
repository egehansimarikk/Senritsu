//! Pure-Rust transliteration engine for dual-layer karaoke lyrics.
//!
//! Converts Japanese Kana (Hiragana & Katakana) to Modified Hepburn Romaji and
//! Cyrillic (Russian / Slavic) script to readable Latin characters, with zero
//! external C dependencies or network calls.

/// Generates an optional Latin reading (Romaji / transliteration) for a lyric line.
///
/// Returns `None` if the line contains no Kana or Cyrillic characters (for example,
/// pure English, Turkish, or other Latin-script lyrics) or if transliteration does
/// not produce a distinct reading.
pub fn transliterate_line(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }

    let has_transliterable = trimmed.chars().any(|c| is_kana(c) || is_cyrillic(c));
    if !has_transliterable {
        return None;
    }

    let chars: Vec<char> = trimmed.chars().collect();
    let mut out = String::with_capacity(trimmed.len() + 16);
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];

        if is_kana(ch) || ch == 'ー' {
            i = transliterate_kana_run(&chars, i, &mut out);
        } else if is_cyrillic(ch) {
            i = transliterate_cyrillic_char(&chars, i, &mut out);
        } else {
            // Normalize full-width Japanese spaces/punctuation only when mixed with transliterated text
            match ch {
                '\u{3000}' => out.push(' '),
                '・' => out.push(' '),
                '、' => out.push_str(", "),
                '。' => out.push('.'),
                '「' | '」' | '『' | '』' => out.push('"'),
                _ => out.push(ch),
            }
            i += 1;
        }
    }

    // Collapse duplicate spaces created around normalized punctuation
    let cleaned = normalize_spaces(&out);
    if cleaned.is_empty() || cleaned == trimmed {
        None
    } else {
        Some(cleaned)
    }
}

#[inline]
fn is_hiragana(c: char) -> bool {
    matches!(c, '\u{3041}'..='\u{3096}')
}

#[inline]
fn is_katakana(c: char) -> bool {
    matches!(c, '\u{30A1}'..='\u{30F6}')
}

#[inline]
fn is_kana(c: char) -> bool {
    is_hiragana(c) || is_katakana(c)
}

#[inline]
fn is_cyrillic(c: char) -> bool {
    matches!(c, '\u{0400}'..='\u{04FF}')
}

/// Normalizes Katakana (`ァ..ヶ`) to Hiragana (`ぁ..ゖ`) so a single Hepburn table handles both.
#[inline]
fn to_hiragana(c: char) -> char {
    if is_katakana(c) {
        char::from_u32(c as u32 - 0x60).unwrap_or(c)
    } else {
        c
    }
}

fn transliterate_kana_run(chars: &[char], start: usize, out: &mut String) -> usize {
    let mut i = start;

    while i < chars.len() {
        let raw = chars[i];
        if raw == 'ー' {
            // Prolonged sound mark: extend the immediately preceding Latin vowel if present.
            if let Some(last_vowel) = out.chars().last().filter(|c| is_ascii_vowel(*c)) {
                out.push(last_vowel);
            }
            i += 1;
            continue;
        }

        if !is_kana(raw) {
            break;
        }

        let h = to_hiragana(raw);

        // Sokuon (small っ / ッ): geminate the following consonant.
        if h == 'っ' {
            if let Some(next_romaji) = peek_kana_romaji(chars, i + 1) {
                if next_romaji.starts_with("ch") {
                    // Modified Hepburn rule: っち -> tchi, っちゃ -> tcha
                    out.push('t');
                } else if let Some(first_c) = next_romaji.chars().next()
                    && first_c.is_ascii_alphabetic()
                    && !is_ascii_vowel(first_c)
                {
                    out.push(first_c);
                }
            }
            i += 1;
            continue;
        }

        // Syllabic ん / ン: add apostrophe before vowel or 'y' (Hepburn disambiguation).
        if h == 'ん' {
            out.push('n');
            if let Some(next_romaji) = peek_kana_romaji(chars, i + 1)
                && let Some(first_c) = next_romaji.chars().next()
                && (is_ascii_vowel(first_c) || first_c == 'y')
            {
                out.push('\'');
            }
            i += 1;
            continue;
        }

        // Check 2-character yōon / extended katakana digraphs first.
        if i + 1 < chars.len() && is_kana(chars[i + 1]) {
            let h2 = to_hiragana(chars[i + 1]);
            if let Some(digraph) = lookup_kana_digraph(h, h2) {
                out.push_str(digraph);
                i += 2;
                continue;
            }
        }

        // Single kana lookup.
        if let Some(monograph) = lookup_kana_single(h) {
            out.push_str(monograph);
        } else {
            out.push(raw);
        }
        i += 1;
    }

    i
}

fn peek_kana_romaji(chars: &[char], idx: usize) -> Option<&'static str> {
    if idx >= chars.len() || !is_kana(chars[idx]) {
        return None;
    }
    let h1 = to_hiragana(chars[idx]);
    if idx + 1 < chars.len() && is_kana(chars[idx + 1]) {
        let h2 = to_hiragana(chars[idx + 1]);
        if let Some(d) = lookup_kana_digraph(h1, h2) {
            return Some(d);
        }
    }
    lookup_kana_single(h1)
}

fn lookup_kana_digraph(a: char, b: char) -> Option<&'static str> {
    match (a, b) {
        // Standard yōon
        ('き', 'ゃ') => Some("kya"),
        ('き', 'ゅ') => Some("kyu"),
        ('き', 'ょ') => Some("kyo"),
        ('ぎ', 'ゃ') => Some("gya"),
        ('ぎ', 'ゅ') => Some("gyu"),
        ('ぎ', 'ょ') => Some("gyo"),
        ('し', 'ゃ') => Some("sha"),
        ('し', 'ゅ') => Some("shu"),
        ('し', 'ょ') => Some("sho"),
        ('し', 'ぇ') => Some("she"),
        ('じ', 'ゃ') => Some("ja"),
        ('じ', 'ゅ') => Some("ju"),
        ('じ', 'ょ') => Some("jo"),
        ('じ', 'ぇ') => Some("je"),
        ('ち', 'ゃ') => Some("cha"),
        ('ち', 'ゅ') => Some("chu"),
        ('ち', 'ょ') => Some("cho"),
        ('ち', 'ぇ') => Some("che"),
        ('ぢ', 'ゃ') => Some("ja"),
        ('ぢ', 'ゅ') => Some("ju"),
        ('ぢ', 'ょ') => Some("jo"),
        ('に', 'ゃ') => Some("nya"),
        ('に', 'ゅ') => Some("nyu"),
        ('に', 'ょ') => Some("nyo"),
        ('ひ', 'ゃ') => Some("hya"),
        ('ひ', 'ゅ') => Some("hyu"),
        ('ひ', 'ょ') => Some("hyo"),
        ('び', 'ゃ') => Some("bya"),
        ('び', 'ゅ') => Some("byu"),
        ('び', 'ょ') => Some("byo"),
        ('ぴ', 'ゃ') => Some("pya"),
        ('ぴ', 'ゅ') => Some("pyu"),
        ('ぴ', 'ょ') => Some("pyo"),
        ('み', 'ゃ') => Some("mya"),
        ('み', 'ゅ') => Some("myu"),
        ('み', 'ょ') => Some("myo"),
        ('り', 'ゃ') => Some("rya"),
        ('り', 'ゅ') => Some("ryu"),
        ('り', 'ょ') => Some("ryo"),

        // Extended Katakana loanword combinations (normalized to Hiragana)
        ('ふ', 'ぁ') => Some("fa"),
        ('ふ', 'ぃ') => Some("fi"),
        ('ふ', 'ぇ') => Some("fe"),
        ('ふ', 'ぉ') => Some("fo"),
        ('ふ', 'ゅ') => Some("fyu"),
        ('ゔ', 'ぁ') => Some("va"),
        ('ゔ', 'ぃ') => Some("vi"),
        ('ゔ', 'ぇ') => Some("ve"),
        ('ゔ', 'ぉ') => Some("vo"),
        ('ゔ', 'ゅ') => Some("vyu"),
        ('て', 'ぃ') => Some("ti"),
        ('て', 'ゅ') => Some("tyu"),
        ('で', 'ぃ') => Some("di"),
        ('で', 'ゅ') => Some("dyu"),
        ('と', 'ぅ') => Some("tu"),
        ('ど', 'ぅ') => Some("du"),
        ('う', 'ぃ') => Some("wi"),
        ('う', 'ぇ') => Some("we"),
        ('う', 'ぉ') => Some("wo"),
        ('つ', 'ぁ') => Some("tsa"),
        ('つ', 'ぃ') => Some("tsi"),
        ('つ', 'ぇ') => Some("tse"),
        ('つ', 'ぉ') => Some("tso"),
        ('く', 'ぁ') => Some("kwa"),
        ('く', 'ぃ') => Some("kwi"),
        ('く', 'ぇ') => Some("kwe"),
        ('く', 'ぉ') => Some("kwo"),
        _ => None,
    }
}

fn lookup_kana_single(c: char) -> Option<&'static str> {
    match c {
        'あ' => Some("a"),
        'い' => Some("i"),
        'う' => Some("u"),
        'え' => Some("e"),
        'お' => Some("o"),
        'か' => Some("ka"),
        'き' => Some("ki"),
        'く' => Some("ku"),
        'け' => Some("ke"),
        'こ' => Some("ko"),
        'が' => Some("ga"),
        'ぎ' => Some("gi"),
        'ぐ' => Some("gu"),
        'げ' => Some("ge"),
        'ご' => Some("go"),
        'さ' => Some("sa"),
        'し' => Some("shi"),
        'す' => Some("su"),
        'せ' => Some("se"),
        'そ' => Some("so"),
        'ざ' => Some("za"),
        'じ' => Some("ji"),
        'ず' => Some("zu"),
        'ぜ' => Some("ze"),
        'ぞ' => Some("zo"),
        'た' => Some("ta"),
        'ち' => Some("chi"),
        'つ' => Some("tsu"),
        'て' => Some("te"),
        'と' => Some("to"),
        'だ' => Some("da"),
        'ぢ' => Some("ji"),
        'づ' => Some("zu"),
        'で' => Some("de"),
        'ど' => Some("do"),
        'な' => Some("na"),
        'に' => Some("ni"),
        'ぬ' => Some("nu"),
        'ね' => Some("ne"),
        'の' => Some("no"),
        'は' => Some("ha"),
        'ひ' => Some("hi"),
        'ふ' => Some("fu"),
        'へ' => Some("he"),
        'ほ' => Some("ho"),
        'ば' => Some("ba"),
        'び' => Some("bi"),
        'ぶ' => Some("bu"),
        'べ' => Some("be"),
        'ぼ' => Some("bo"),
        'ぱ' => Some("pa"),
        'ぴ' => Some("pi"),
        'ぷ' => Some("pu"),
        'ぺ' => Some("pe"),
        'ぽ' => Some("po"),
        'ま' => Some("ma"),
        'み' => Some("mi"),
        'む' => Some("mu"),
        'め' => Some("me"),
        'も' => Some("mo"),
        'や' => Some("ya"),
        'ゆ' => Some("yu"),
        'よ' => Some("yo"),
        'ら' => Some("ra"),
        'り' => Some("ri"),
        'る' => Some("ru"),
        'れ' => Some("re"),
        'ろ' => Some("ro"),
        'わ' => Some("wa"),
        'ゐ' => Some("wi"),
        'ゑ' => Some("we"),
        'を' => Some("o"),
        'ん' => Some("n"),
        'ゔ' => Some("vu"),
        // Standalone small kana fallbacks
        'ぁ' => Some("a"),
        'ぃ' => Some("i"),
        'ぅ' => Some("u"),
        'ぇ' => Some("e"),
        'ぉ' => Some("o"),
        'ゃ' => Some("ya"),
        'ゅ' => Some("yu"),
        'ょ' => Some("yo"),
        'ゎ' => Some("wa"),
        'ヵ' | 'ゕ' => Some("ka"),
        'ヶ' | 'ゖ' => Some("ke"),
        _ => None,
    }
}

fn transliterate_cyrillic_char(chars: &[char], idx: usize, out: &mut String) -> usize {
    let ch = chars[idx];
    let is_upper = ch.is_uppercase();
    let lower = ch.to_lowercase().next().unwrap_or(ch);

    // Determine if this uppercase letter is part of an ALL-CAPS word (so "ЧТО" -> "CHTO", "Что" -> "Chto")
    let all_caps = is_upper
        && chars
            .get(idx + 1)
            .is_some_and(|next| next.is_uppercase() && is_cyrillic(*next));

    let mapped: &str = match lower {
        'а' => "a",
        'б' => "b",
        'в' => "v",
        'г' => "g",
        'д' => "d",
        'е' => "e",
        'ё' => "yo",
        'ж' => "zh",
        'з' => "z",
        'и' => "i",
        'й' => "y",
        'к' => "k",
        'л' => "l",
        'м' => "m",
        'н' => "n",
        'о' => "o",
        'п' => "p",
        'р' => "r",
        'с' => "s",
        'т' => "t",
        'у' => "u",
        'ф' => "f",
        'х' => "kh",
        'ц' => "ts",
        'ч' => "ch",
        'ш' => "sh",
        'щ' => "shch",
        'ъ' => "",
        'ы' => "y",
        'ь' => "'",
        'э' => "e",
        'ю' => "yu",
        'я' => "ya",
        // Common Slavic / Ukrainian / Belarusian / Serbian Cyrillic letters
        'і' => "i",
        'ї' => "yi",
        'є' => "ye",
        'ґ' => "g",
        'ў' => "w",
        'ђ' => "dj",
        'љ' => "lj",
        'њ' => "nj",
        'ћ' => "c",
        'џ' => "dz",
        'ј' => "j",
        _ => {
            out.push(ch);
            return idx + 1;
        }
    };

    if mapped.is_empty() {
        return idx + 1;
    }

    if is_upper {
        if all_caps {
            for c in mapped.chars() {
                out.push(c.to_ascii_uppercase());
            }
        } else {
            let mut mchars = mapped.chars();
            if let Some(first) = mchars.next() {
                out.push(first.to_ascii_uppercase());
                out.extend(mchars);
            }
        }
    } else {
        out.push_str(mapped);
    }

    idx + 1
}

#[inline]
fn is_ascii_vowel(c: char) -> bool {
    matches!(c.to_ascii_lowercase(), 'a' | 'i' | 'u' | 'e' | 'o')
}

fn normalize_spaces(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = false;
    for c in s.trim().chars() {
        if c == ' ' {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(c);
            prev_space = false;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hiragana_and_yoon_to_hepburn_romaji() {
        assert_eq!(
            transliterate_line("さくら きゃ しゅ ちょ").as_deref(),
            Some("sakura kya shu cho")
        );
        assert_eq!(
            transliterate_line("きっと まっちゃ こんや").as_deref(),
            Some("kitto matcha kon'ya")
        );
        assert_eq!(
            transliterate_line("つなぐ しんじて ふわふわ").as_deref(),
            Some("tsunagu shinjite fuwafuwa")
        );
    }

    #[test]
    fn katakana_and_long_vowel_mark_to_romaji() {
        assert_eq!(
            transliterate_line("コーヒー と スーパー ラーメン").as_deref(),
            Some("koohii to suupaa raamen")
        );
        assert_eq!(
            transliterate_line("ロケット ファンタジー ヴァイオリン").as_deref(),
            Some("roketto fantajii vaiorin")
        );
    }

    #[test]
    fn cyrillic_to_latin_transliteration() {
        assert_eq!(
            transliterate_line("Привет, мир!").as_deref(),
            Some("Privet, mir!")
        );
        assert_eq!(
            transliterate_line("Жизнь, счастье, Ёжик, Юг, Яркий").as_deref(),
            Some("Zhizn', schast'e, Yozhik, Yug, Yarkiy")
        );
        assert_eq!(
            transliterate_line("Щука и Чайка").as_deref(),
            Some("Shchuka i Chayka")
        );
    }

    #[test]
    fn pure_english_and_turkish_return_none() {
        assert_eq!(transliterate_line("Never gonna give you up"), None);
        assert_eq!(
            transliterate_line("Şarkı sözleri güzel görünüyor, ışıklar sönüyor"),
            None
        );
        assert_eq!(transliterate_line("   "), None);
        assert_eq!(transliterate_line("12345 !?"), None);
    }

    #[test]
    fn mixed_kanji_and_kana_preserves_kanji_safely() {
        assert_eq!(
            transliterate_line("夜に駆ける").as_deref(),
            Some("夜ni駆keru")
        );
    }
}
