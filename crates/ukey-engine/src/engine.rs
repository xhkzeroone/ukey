use crate::letter::{Letter, Mark, Tone};
use crate::syllable;
use crate::{InputMethod, Options};

/// Việc một phím có thể làm với từ đang gõ.
#[derive(Clone, Copy, Debug)]
enum Action {
    Tone(Tone),
    ClearTone,
    /// Thêm mũ. Telex: chỉ vào chữ cùng loại (`aa`, `ee`, `oo`). VNI `6`: vào a/e/o bất kỳ.
    Hat {
        only: Option<char>,
    },
    /// Thêm móc cho u/o (cặp `uo` → `ươ`). Telex `w` còn thêm trăng cho `a` và tự đứng thành `ư`.
    Horn {
        breve: bool,
        standalone: bool,
    },
    /// VNI `8`.
    Breve,
    /// `dd` / VNI `9`.
    Bar,
}

fn action_for(method: InputMethod, key: char) -> Option<Action> {
    let k = key.to_ascii_lowercase();
    let action = match method {
        InputMethod::Telex => match k {
            's' => Action::Tone(Tone::Sac),
            'f' => Action::Tone(Tone::Huyen),
            'r' => Action::Tone(Tone::Hoi),
            'x' => Action::Tone(Tone::Nga),
            'j' => Action::Tone(Tone::Nang),
            'z' => Action::ClearTone,
            'a' | 'e' | 'o' => Action::Hat { only: Some(k) },
            'w' => Action::Horn {
                breve: true,
                standalone: true,
            },
            'd' => Action::Bar,
            _ => return None,
        },
        InputMethod::Vni => match k {
            '1' => Action::Tone(Tone::Sac),
            '2' => Action::Tone(Tone::Huyen),
            '3' => Action::Tone(Tone::Hoi),
            '4' => Action::Tone(Tone::Nga),
            '5' => Action::Tone(Tone::Nang),
            '0' => Action::ClearTone,
            '6' => Action::Hat { only: None },
            '7' => Action::Horn {
                breve: false,
                standalone: false,
            },
            '8' => Action::Breve,
            '9' => Action::Bar,
            _ => return None,
        },
    };
    Some(action)
}

/// Một cách sửa từ: đặt dấu phụ cho một hoặc vài chữ.
type Edit = Vec<(usize, Mark)>;

/// Bộ gõ cho một từ. Không biết gì về bàn phím hay Wayland: nhận ký tự, trả chuỗi.
///
/// Vòng đời: gọi [`Engine::process`] cho mỗi phím. Nếu trả `false`, phím không thuộc về từ
/// (dấu cách, dấu câu…): lấy [`Engine::commit`] ra trước rồi mới chuyển phím đi.
#[derive(Debug, Clone, Default)]
pub struct Engine {
    options: Options,
    letters: Vec<Letter>,
    tone: Tone,
    /// Các phím đã gõ, dùng để khôi phục từ tiếng Anh.
    raw: String,
    /// Đã có biến đổi nào chưa (nếu chưa thì không cần khôi phục).
    transformed: bool,
    /// Người dùng đã hủy một biến đổi (`ss`, `aaa`, `ww`): từ này gõ thẳng, không biến đổi nữa.
    /// Lưu độ dài `raw` lúc hủy, để biết phím hủy có phải phím cuối của từ không.
    undone_at: Option<usize>,
    /// Đã xóa lùi: `raw` không còn khớp với chữ trên màn hình nên tắt khôi phục.
    backspaced: bool,
    /// Vị trí chữ `ư` sinh ra từ `w` đứng một mình, để `ww` trả về `w`.
    standalone_u: Option<usize>,
}

impl Engine {
    pub fn new(options: Options) -> Self {
        Engine {
            options,
            ..Engine::default()
        }
    }

    pub fn options(&self) -> Options {
        self.options
    }

    /// Đúng các phím đã gõ cho từ này (ví dụ `vn` để tra gõ tắt).
    /// `None` nếu đã xóa lùi, vì khi đó chuỗi phím không còn khớp với chữ trên màn hình.
    pub fn typed_keys(&self) -> Option<&str> {
        (!self.backspaced && !self.raw.is_empty()).then_some(self.raw.as_str())
    }

    /// Đổi kiểu gõ. Từ đang gõ dở bị bỏ, nên hãy `commit` trước nếu cần giữ.
    pub fn set_options(&mut self, options: Options) {
        self.options = options;
        self.reset();
    }

    pub fn is_empty(&self) -> bool {
        self.letters.is_empty()
    }

    pub fn reset(&mut self) {
        *self = Engine::new(self.options);
    }

    /// Xử lý một ký tự. `false`: ký tự không thuộc từ, từ hiện tại không đổi.
    pub fn process(&mut self, key: char) -> bool {
        let accepted = match self.options.method {
            InputMethod::Telex => key.is_ascii_alphabetic(),
            InputMethod::Vni => {
                key.is_ascii_alphabetic() || (key.is_ascii_digit() && !self.letters.is_empty())
            }
        };
        if !accepted {
            return false;
        }
        self.raw.push(key);
        if self.undone_at.is_none()
            && let Some(action) = action_for(self.options.method, key)
            && self.apply(action, key)
        {
            self.transformed = true;
            return true;
        }
        self.letters.push(Letter::new(key));
        true
    }

    /// Xóa chữ cuối. `false`: không còn gì để xóa, hãy để ứng dụng tự xử lý phím xóa.
    pub fn backspace(&mut self) -> bool {
        if self.letters.pop().is_none() {
            return false;
        }
        self.backspaced = true;
        if self.standalone_u.is_some_and(|i| i >= self.letters.len()) {
            self.standalone_u = None;
        }
        if !self.letters.iter().any(|l| l.is_vowel()) {
            self.tone = Tone::None;
        }
        if self.letters.is_empty() {
            self.reset();
        }
        true
    }

    /// Chuỗi đang soạn, hiển thị cho người dùng.
    pub fn preedit(&self) -> String {
        let tone_at = match self.tone {
            Tone::None => None,
            _ => syllable::tone_position(&self.letters, self.options.tone_style),
        };
        self.letters
            .iter()
            .enumerate()
            .map(|(i, l)| {
                l.render(if Some(i) == tone_at {
                    self.tone
                } else {
                    Tone::None
                })
            })
            .collect()
    }

    /// Kết thúc từ: trả chuỗi cuối cùng và làm trống bộ gõ.
    ///
    /// Từ không đúng chính tả tiếng Việt được trả về đúng các phím đã gõ (nếu bật `auto_restore`),
    /// trừ khi phím cuối cùng là phím hủy: `buss` → `bus`, `ww` → `w` là cố ý, còn `office` thì khôi phục.
    pub fn commit(&mut self) -> String {
        let undo_was_last = self.undone_at == Some(self.raw.len());
        let restore = self.options.auto_restore
            && self.transformed
            && !undo_was_last
            && !self.backspaced
            && !syllable::is_valid(&self.letters);
        let text = if restore {
            std::mem::take(&mut self.raw)
        } else {
            self.preedit()
        };
        self.reset();
        text
    }

    fn apply(&mut self, action: Action, key: char) -> bool {
        match action {
            Action::Tone(tone) => self.apply_tone(tone, key),
            Action::ClearTone => {
                let had_tone = self.tone != Tone::None;
                self.tone = Tone::None;
                had_tone
            }
            Action::Hat { only } => {
                let edits = self
                    .vowels_from_right()
                    .filter(|&i| {
                        let base = self.letters[i].base;
                        only.map_or(matches!(base, 'a' | 'e' | 'o'), |c| base == c)
                    })
                    .map(|i| vec![(i, Mark::Hat)])
                    .collect();
                self.apply_edits(edits, key)
            }
            Action::Horn { breve, standalone } => {
                let mut edits: Vec<Edit> = Vec::new();
                if let Some(i) = self.uo_pair() {
                    edits.push(vec![(i, Mark::Horn), (i + 1, Mark::Horn)]);
                }
                for i in self.vowels_from_right() {
                    match self.letters[i].base {
                        'o' | 'u' => edits.push(vec![(i, Mark::Horn)]),
                        'a' if breve => edits.push(vec![(i, Mark::Breve)]),
                        _ => {}
                    }
                }
                self.apply_edits(edits, key) || (standalone && self.push_standalone_u(key))
            }
            Action::Breve => {
                let edits = self
                    .vowels_from_right()
                    .filter(|&i| self.letters[i].base == 'a')
                    .map(|i| vec![(i, Mark::Breve)])
                    .collect();
                self.apply_edits(edits, key)
            }
            Action::Bar => {
                let edits = match self.letters.first() {
                    Some(l) if l.base == 'd' => vec![vec![(0, Mark::Bar)]],
                    _ => Vec::new(),
                };
                self.apply_edits(edits, key)
            }
        }
    }

    fn apply_tone(&mut self, tone: Tone, key: char) -> bool {
        if !self.letters.iter().any(|l| l.is_vowel()) {
            return false;
        }
        if self.tone == tone {
            // `ss` → bỏ dấu, gõ chữ s.
            self.tone = Tone::None;
            self.letters.push(Letter::new(key));
            self.undone_at = Some(self.raw.len());
            return true;
        }
        if !syllable::is_plausible(&self.letters) {
            return false;
        }
        self.tone = tone;
        true
    }

    /// Thử lần lượt từng cách sửa, giữ cách đầu tiên cho ra âm tiết hợp lý.
    /// Nếu chữ đích đã có sẵn dấu đó thì hủy dấu và gõ thẳng phím.
    fn apply_edits(&mut self, edits: Vec<Edit>, key: char) -> bool {
        for edit in edits {
            if edit.iter().all(|&(i, mark)| self.letters[i].mark == mark) {
                self.undo(&edit, key);
                return true;
            }
            if !edit.iter().all(|&(i, mark)| self.letters[i].accepts(mark)) {
                continue;
            }
            let saved: Vec<Mark> = edit.iter().map(|&(i, _)| self.letters[i].mark).collect();
            for &(i, mark) in &edit {
                self.letters[i].mark = mark;
            }
            if syllable::is_plausible(&self.letters) {
                return true;
            }
            for (&(i, _), mark) in edit.iter().zip(saved) {
                self.letters[i].mark = mark;
            }
        }
        false
    }

    fn undo(&mut self, edit: &Edit, key: char) {
        self.undone_at = Some(self.raw.len());
        if let [(i, Mark::Horn)] = edit.as_slice()
            && self.standalone_u == Some(*i)
        {
            // `ww` → `w`.
            let upper = self.letters[*i].upper;
            self.letters[*i] = Letter::new(if upper { 'W' } else { 'w' });
            self.standalone_u = None;
            return;
        }
        for &(i, _) in edit {
            self.letters[i].mark = Mark::None;
        }
        self.letters.push(Letter::new(key));
    }

    fn push_standalone_u(&mut self, key: char) -> bool {
        let u = if key.is_uppercase() { 'U' } else { 'u' };
        self.letters.push(Letter::with_mark(u, Mark::Horn));
        if syllable::is_plausible(&self.letters) {
            self.standalone_u = Some(self.letters.len() - 1);
            true
        } else {
            self.letters.pop();
            false
        }
    }

    /// Cụm nguyên âm cuối cùng: chỉ biến đổi trong cụm này (`windo` + `w` không chạm tới chữ đầu).
    fn last_vowel_run(&self) -> std::ops::Range<usize> {
        let Some(last) = self.letters.iter().rposition(|l| l.is_vowel()) else {
            return 0..0;
        };
        let start = self.letters[..last]
            .iter()
            .rposition(|l| !l.is_vowel())
            .map_or(0, |i| i + 1);
        start..last + 1
    }

    fn vowels_from_right(&self) -> impl Iterator<Item = usize> + use<> {
        self.last_vowel_run().rev()
    }

    /// Vị trí `u` của cặp `uo` trong cụm nguyên âm cuối (kể cả `ưo`, `uơ`).
    fn uo_pair(&self) -> Option<usize> {
        let run = self.last_vowel_run();
        let start = run.start;
        self.letters[run]
            .windows(2)
            .rposition(|w| w[0].base == 'u' && w[1].base == 'o')
            .map(|i| start + i)
    }
}
