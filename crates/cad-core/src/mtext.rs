/// 清洗 AutoCAD TEXT / MTEXT 中的格式化控制码与特殊转义字符，保留换行与真实可读内容。
/// 支持：
/// - `\P` -> 换行
/// - `\~` -> 空格
/// - `\\`, `\{`, `\}` -> 字面反斜杠/花括号
/// - `\S上^下;` 或 `\S分子/分母;` -> 堆叠分数/公差可读化
/// - `\f...;`, `\F...;`, `\C...;`, `\H...;`, `\W...;`, `\Q...;`, `\T...;`, `\A...;`, `\p...;` 等格式标签剥离
/// - `\L`, `\l`, `\O`, `\o`, `\K`, `\k` 下划线/上划线开关剥离
/// - `\U+XXXX` Unicode 转义解码
/// - `%%c` -> `Ø`, `%%d` -> `°`, `%%p` -> `±`, `%%%` -> `%`, `%%u`/`%%o` 开关剥离
pub fn clean_cad_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let chars: Vec<char> = raw.chars().collect();
    let len = chars.len();
    let mut i = 0;

    while i < len {
        let ch = chars[i];
        if ch == '{' || ch == '}' {
            // MTEXT 分组花括号直接跳过（转义的 \{ \} 已在反斜杠分支处理）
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
                    // 堆叠文本 \S+0.02^-0.01; 或 \S1/2;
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
                    // 参数直到 ';' 结束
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

        // 处理传统 %% 控制码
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clean_cad_text() {
        assert_eq!(clean_cad_text(r"{\fSimSun|b0|i0;直径%%c25%%p0.02\P角度45%%d}"), "直径Ø25±0.02\n角度45°");
        assert_eq!(clean_cad_text(r"\A1;100\S+0.05^-0.02;"), "100+0.05/-0.02");
        assert_eq!(clean_cad_text(r"\U+220550"), "∅50");
    }
}
