/// 字面步长按 Unicode 码点排列，单位为千分之一 em。表外字符按一格估计。
/// 使用调用方的实测字宽，适合固定区域的界面标签，不替代复杂文字塑形。
#[derive(Clone, Copy)]
pub struct GlyphWidths<'a>(pub &'a [u16]);

impl GlyphWidths<'_> {
    /// 单个字符的估算宽度，单位为 em。
    pub fn advance(self, ch: char) -> f32 {
        self.0.get(ch as usize).map_or(1., |&w| w as f32 / 1000.)
    }

    /// 给定以 em 为单位的宽度与行数，判断能否放下全部文本。
    // 先按词换行，过长的单词和中日韩文字可逐字折行。空格只在行内占宽。
    pub fn fits(self, text: &str, width: f32, lines: usize, wrap: bool) -> bool {
        let mut left = lines;
        for line in text.split('\n') {
            if left == 0 {
                return false;
            }
            left -= 1;
            let (mut x, mut gap) = (0., 0.);
            for part in line.split_inclusive(char::is_whitespace) {
                let word = part.trim_end();
                if word.is_empty() {
                    gap += part.chars().map(|c| self.advance(c)).sum::<f32>();
                    continue;
                }
                let w = word.chars().map(|c| self.advance(c)).sum::<f32>();
                if x + gap + w <= width {
                    x += gap + w;
                } else if !wrap {
                    return false;
                } else {
                    if x > 0. {
                        if left == 0 {
                            return false;
                        }
                        left -= 1;
                        x = 0.;
                    }
                    for ch in word.chars() {
                        let a = self.advance(ch);
                        if a > width {
                            return false;
                        }
                        if x + a > width {
                            if left == 0 {
                                return false;
                            }
                            left -= 1;
                            x = 0.;
                        }
                        x += a;
                    }
                }
                gap = part[word.len()..].chars().map(|c| self.advance(c)).sum();
            }
        }
        true
    }

    /// 在给定像素范围内使用设计字号或能放下的最大整数字号。
    /// 行高为字号倍数，最小字号为 1 像素，保留一像素横向余量。
    pub fn size(
        self,
        text: &str,
        base: f32,
        width: f32,
        height: f32,
        line: f32,
        wrap: bool,
    ) -> f32 {
        if width <= 0. || height <= 0. || base <= 1. || line <= 0. || text.is_empty() {
            return base;
        }
        let fits_at = |px: f32| {
            self.fits(
                text,
                (width - 1.).max(0.5) / px,
                (height / (line * px) + 0.001) as usize,
                wrap,
            )
        };
        if fits_at(base) {
            return base;
        }
        // 限制字形图集的字号档数。每次从设计字号算，避免切换语言时越缩越小。
        let (mut lo, mut hi) = (1, base.ceil() as i32);
        while lo + 1 < hi {
            let mid = (lo + hi) / 2;
            if fits_at(mid as f32) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        lo as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn measured_widths_and_missing_glyphs() {
        let mut table = [1000; 128];
        table[b'i' as usize] = 250;
        table[b' ' as usize] = 500;
        let glyphs = GlyphWidths(&table);
        assert!(glyphs.fits("ii 字", 2., 1, false));
        assert!(!glyphs.fits("ii 字", 1.99, 1, false));
        assert_eq!(glyphs.size("iiii", 12.5, 13.5, 16., 1., false), 12.5);
        assert_eq!(glyphs.size("iiii", 12.5, 13., 16., 1., false), 12.);
        assert!(!glyphs.fits("字", 0.9, 3, true));
        assert!(!glyphs.fits("i\n", 1., 1, true));
    }

    #[test]
    fn fit_respects_width_height_and_original_size() {
        let fit = |text, h, wrap| GlyphWidths(&[]).size(text, 16., 81., h, 1.25, wrap);
        assert_eq!(fit("Класс", 20., false), 16.);
        assert_eq!(fit("Достижения", 20., false), 8.);
        assert_eq!(fit("Достижения", 40., true), 16.);
        assert_eq!(fit("Класс\nКласс", 20., false), 8.);
        assert_eq!(fit("Класс", 20., false), 16.);
        assert_eq!(fit("А   Б", 20., false), 16.);
        assert!(fit("А   БВ", 20., false) < 16.);
        assert!(fit("АБВ ГДЕ ЖЗИ", 40., true) < 16.);
    }
}
