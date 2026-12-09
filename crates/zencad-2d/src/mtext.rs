//! 清洗 AutoCAD TEXT / MTEXT 中的格式化控制码与特殊转义字符，保留可读工程文案。

pub fn clean_cad_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let chars: Vec<char> = raw.chars().collect();
    let len = chars.len();
    let mut i = 0;

    while i < len {
        let ch = chars[i];
        if ch == '{' || ch == '}' {
            i += 1;
            continue;
        }
        if ch == '\\' && i + 1 < len {
            let next = chars[i + 1];
            match next {
                '\\' | '{' | '}' => {
                    out.push(next);
                    i += 2;
                    continue;
                }
                'P' => {
                    out.push('\n');
                    i += 2;
                    continue;
                }
                '~' => {
                    out.push(' ');
                    i += 2;
                    continue;
                }
                'L' | 'l' | 'O' | 'o' | 'K' | 'k' => {
                    i += 2;
                    continue;
                }
                'U' | 'u' if i + 6 < len && chars[i + 2] == '+' => {
                    let hex: String = chars[i + 3..i + 7].iter().collect();
                    if let Ok(code) = u32::from_str_radix(&hex, 16) {
                        if let Some(decoded) = char::from_u32(code) {
                            out.push(decoded);
                            i += 7;
                            continue;
                        }
                    }
                    out.push(ch);
                    i += 1;
                    continue;
                }
                'S' => {
                    i += 2;
                    let start = i;
                    while i < len && chars[i] != ';' {
                        i += 1;
                    }
                    let body: String = chars[start..i].iter().collect();
                    if let Some((top, bot)) = body.split_once('^') {
                        let top = top.trim();
                        let bot = bot.trim();
                        if bot.is_empty() {
                            out.push_str(top);
                        } else if top.is_empty() {
                            out.push_str(bot);
                        } else {
                            out.push_str(top);
                            out.push('/');
                            out.push_str(bot);
                        }
                    } else {
                        out.push_str(body.trim());
                    }
                    if i < len && chars[i] == ';' {
                        i += 1;
                    }
                    continue;
                }
                'f' | 'F' | 'C' | 'c' | 'H' | 'h' | 'W' | 'w' | 'Q' | 'q' | 'T' | 't' | 'A'
                | 'a' | 'p' => {
                    i += 2;
                    while i < len && chars[i] != ';' {
                        i += 1;
                    }
                    if i < len && chars[i] == ';' {
                        i += 1;
                    }
                    continue;
                }
                _ => {
                    out.push(ch);
                    i += 1;
                    continue;
                }
            }
        }

        if ch == '%' && i + 2 < len && chars[i + 1] == '%' {
            let code = chars[i + 2];
            match code {
                'c' | 'C' => {
                    out.push('Ø');
                    i += 3;
                    continue;
                }
                'd' | 'D' => {
                    out.push('°');
                    i += 3;
                    continue;
                }
                'p' | 'P' => {
                    out.push('±');
                    i += 3;
                    continue;
                }
                '%' => {
                    out.push('%');
                    i += 3;
                    continue;
                }
                'u' | 'U' | 'o' | 'O' | 'k' | 'K' => {
                    i += 3;
                    continue;
                }
                _ => {}
            }
        }

        out.push(ch);
        i += 1;
    }

    out.trim_end().to_string()
}
