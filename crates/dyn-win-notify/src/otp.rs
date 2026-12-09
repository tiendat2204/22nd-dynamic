//! One-time codes in a notification's text ("Your code is 482913" gives `"482913"`). Pure.
//!
//! A code is 4 to 8 digits in one run, or two equal groups of 3 or 4 split by a hyphen or a
//! space, within [`REACH`] characters of a keyword (code, OTP, verification, mã, 验证码 ...).
//! Years, dates, times, decimals, amounts, phone / order / tracking numbers are not codes;
//! with several candidates the one nearest a keyword wins.

/// A notification's text is short; this bounds the work on a very long one.
const MAX_TEXT: usize = 1200;
/// Characters allowed between a keyword and the digits.
const REACH: usize = 40;

/// How a keyword pattern is matched. In a pattern, `' '` is one or more spaces and `'~'` an
/// optional `-` or space.
#[derive(Clone, Copy)]
enum Kind {
    /// A whole word: no letter or digit on either side.
    Word,
    /// A word start followed by up to `n` more letters (`verif` matches `verification`).
    Prefix(usize),
    /// Matched anywhere (scripts without spaces between words).
    Script,
}

struct Pat {
    p: &'static str,
    kind: Kind,
    /// "code"-like words, which also name codes that are not one-time codes ("promo code").
    family: bool,
}

const fn w(p: &'static str) -> Pat {
    Pat { p, kind: Kind::Word, family: false }
}
const fn code(p: &'static str) -> Pat {
    Pat { p, kind: Kind::Word, family: true }
}
const fn pre(p: &'static str) -> Pat {
    Pat { p, kind: Kind::Prefix(usize::MAX), family: false }
}
const fn sc(p: &'static str) -> Pat {
    Pat { p, kind: Kind::Script, family: false }
}

/// Keywords, lower case.
const KEYWORDS: &[Pat] = &[
    code("code"),
    code("codice"),
    code("codigo"),
    code("código"),
    Pat { p: "код", kind: Kind::Prefix(2), family: true },
    code("mã"),
    w("passcode"),
    w("pass code"),
    w("one~time"),
    pre("verif"),
    pre("vérif"),
    pre("authenti"),
    w("usage unique"),
    w("un solo uso"),
    w("un sólo uso"),
    w("uso unico"),
    w("uso único"),
    w("monouso"),
    w("una tantum"),
    w("einmal~code"),
    w("einmal~passwort"),
    w("einmal~kennwort"),
    pre("bestätigungs"),
    w("sicherheits~code"),
    w("anmelde~code"),
    w("login~code"),
    w("zugangscode"),
    w("freigabecode"),
    pre("одноразов"),
    pre("подтвержден"),
    pre("проверочн"),
    pre("парол"),
    w("otp"),
    w("totp"),
    w("xác thực"),
    w("xac thuc"),
    w("xác nhận"),
    w("xac nhan"),
    w("xác minh"),
    w("xac minh"),
    sc("验证"),
    sc("驗證"),
    sc("校验"),
    sc("校驗"),
    sc("动态码"),
    sc("動態碼"),
    sc("动态密码"),
    sc("動態密碼"),
    sc("一次性"),
    sc("安全码"),
    sc("安全碼"),
    sc("确认码"),
    sc("確認碼"),
    sc("授权码"),
    sc("授權碼"),
    sc("登录码"),
    sc("登入碼"),
    sc("短信码"),
    sc("認証"),
    sc("検証"),
    sc("確認コード"),
    sc("確認番号"),
    sc("暗証番号"),
    sc("ワンタイム"),
    sc("パスコード"),
    sc("コード"),
    sc("인증"),
    sc("확인~코드"),
    sc("보안~코드"),
    sc("일회용"),
    sc("확인번호"),
    sc("رمز"),
    sc("كود"),
    sc("تحقق"),
    sc("لمرة واحدة"),
    sc("कोड"),
    sc("ओटीपी"),
    sc("सत्यापन"),
    sc("वेरिफिकेशन"),
    sc("पासकोड"),
    sc("वन~टाइम"),
];

/// Upper case only: "PIN" and "TAN" are also short words.
const SHORT_KEYWORDS: &[&str] = &["OTP", "TOTP", "PIN", "TAN", "2FA", "MFA"];

/// A word right before "code" that makes it another kind of code (its end is compared).
const NOT_BEFORE_CODE: &[&str] = &[
    "zip", "post", "postal", "area", "country", "dial", "promo", "promotional", "discount", "coupon", "voucher", "gift",
    "referral", "invite", "source", "error", "status", "exit", "response", "tracking", "product", "qr", "bar", "color",
    "colour", "reward", "gutschein", "rabatt", "aktions",
];
/// A word right after "code" (or "code de ...") that makes it another kind of code (its start is compared).
const NOT_AFTER_CODE: &[&str] = &[
    "postal", "promo", "descuento", "desconto", "sconto", "réduction", "seguimiento", "rastreamento", "rastreio",
    "suivi", "barra", "barre", "erro", "error", "erreur", "errore", "client", "pedido", "commande", "ordine", "ordem",
    "spedizione", "fiscale", "review", "base", "freeze",
];
/// Vietnamese words after "mã" naming other codes (order, discount, promo, postal, waybill, error, referral, number,
/// gift, product, customer, staff, tax, barcode, colour); compared whole.
const NOT_AFTER_MA: &[&str] = &[
    "đơn", "giảm", "khuyến", "bưu", "vận", "lỗi", "giới", "số", "quà", "sản", "khách", "nhân", "thuế", "vạch", "qr",
    "màu", "don", "giam", "khuyen", "buu", "van", "loi", "gioi", "so", "qua", "san", "khach", "nhan", "thue", "vach",
    "mau",
];
/// コード after these is not a one-time code (source, coupon, promotion, error, status, gift).
const NOT_BEFORE_KODO: &[&str] = &["ソース", "クーポン", "プロモーション", "エラー", "ステータス", "ギフト"];

/// A word before a number that makes it not a code (an order, an invoice, a phone ...).
const NOT_BEFORE_NUMBER: &[&str] = &[
    "total", "totals", "amount", "user", "users", "room", "rooms", "at", "order", "orders", "invoice", "invoices",
    "tracking", "track", "parcel", "shipment", "package", "ref", "reference", "ticket", "tickets", "booking",
    "reservation", "receipt", "account", "acct", "iban", "card", "case", "tel", "phone", "call", "fax", "mobile", "cell",
    "ordine", "pedido", "commande", "bestellung", "telefon", "teléfono", "telefono", "téléphone", "fattura", "factura",
    "facture", "rechnung", "заказ", "телефон", "đơn", "hàng", "thoại", "sđt", "gọi", "khoản", "stk", "tiền",
];
const NOT_BEFORE_NUMBER_SCRIPT: &[&str] = &["订单", "訂單", "电话", "電話", "注文", "주문", "전화", "رقم"];
/// Words between such a word and the number ("order no. 123").
const FILLER: &[&str] = &["no", "nr", "nº", "n", "number", "id"];

/// The digits of other scripts as ASCII, so "١٢٣٤٥٦" reads like "123456". Nothing else changes.
fn plain(c: char) -> char {
    let base = match c {
        '\u{ff10}'..='\u{ff19}' => 0xff10,
        '\u{0660}'..='\u{0669}' => 0x0660,
        '\u{06f0}'..='\u{06f9}' => 0x06f0,
        '\u{0966}'..='\u{096f}' => 0x0966,
        _ => return c,
    };
    char::from(b'0' + (c as u32 - base) as u8)
}

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric()
}

#[derive(Clone, Copy)]
struct Span {
    start: usize,
    end: usize,
}

/// Where `pat` ends when it matches `text` at `i`.
fn match_at(text: &[char], i: usize, pat: &str) -> Option<usize> {
    let mut j = i;
    for pc in pat.chars() {
        match pc {
            ' ' => {
                let from = j;
                while text.get(j).is_some_and(|c| c.is_whitespace()) {
                    j += 1;
                }
                if j == from {
                    return None;
                }
            }
            '~' => {
                if matches!(text.get(j), Some('-' | ' ')) {
                    j += 1;
                }
            }
            c if text.get(j) == Some(&c) => j += 1,
            _ => return None,
        }
    }
    Some(j)
}

/// The letters from `i` on, and where they end.
fn word_at(l: &[char], i: usize) -> (String, usize) {
    let mut j = i;
    while l.get(j).is_some_and(|c| c.is_alphabetic()) {
        j += 1;
    }
    (l[i.min(j)..j].iter().collect(), j)
}

/// The letters right before `end`.
fn word_before(l: &[char], end: usize) -> String {
    let mut i = end;
    while i > 0 && l[i - 1].is_alphabetic() {
        i -= 1;
    }
    l[i..end].iter().collect()
}

fn skip_space(l: &[char], mut j: usize) -> usize {
    while l.get(j).is_some_and(|c| c.is_whitespace()) {
        j += 1;
    }
    j
}

/// "promo code", "code postal", "mã giảm giá": a code, but not a one-time one.
fn other_code(l: &[char], start: usize, end: usize, ma: bool) -> bool {
    if start >= 2 && (l[start - 1].is_whitespace() || l[start - 1] == '-') {
        let before = word_before(l, start - 1);
        if !before.is_empty() && NOT_BEFORE_CODE.iter().any(|x| before.ends_with(x)) {
            return true;
        }
    }
    if !l.get(end).is_some_and(|c| c.is_whitespace()) {
        return false;
    }
    let (mut word, k) = word_at(l, skip_space(l, end));
    if ma {
        return NOT_AFTER_MA.contains(&word.as_str());
    }
    if matches!(word.as_str(), "de" | "di" | "del" | "do") {
        word = word_at(l, skip_space(l, k)).0;
    } else if word == "d" && matches!(l.get(k), Some('\'' | '\u{2019}')) {
        word = word_at(l, skip_space(l, k + 1)).0;
    }
    !word.is_empty() && NOT_AFTER_CODE.iter().any(|x| word.starts_with(x))
}

fn ends_with_chars(l: &[char], end: usize, s: &str) -> bool {
    let p: Vec<char> = s.chars().collect();
    end >= p.len() && l[end - p.len()..end] == p[..]
}

/// Every keyword in the text (`s` as written, `l` in lower case, index for index).
fn keywords(s: &[char], l: &[char]) -> Vec<Span> {
    let mut out = Vec::new();
    for i in 0..l.len() {
        let free_before = i == 0 || !is_word(l[i - 1]);
        for pat in KEYWORDS {
            if !pat.p.starts_with(l[i]) {
                continue;
            }
            let bounded = !matches!(pat.kind, Kind::Script);
            if bounded && !free_before {
                continue;
            }
            let Some(mut end) = match_at(l, i, pat.p) else { continue };
            if let Kind::Prefix(max) = pat.kind {
                let mut extra = 0;
                while extra < max && l.get(end).is_some_and(|c| c.is_alphabetic()) {
                    end += 1;
                    extra += 1;
                }
            }
            if bounded && l.get(end).is_some_and(|&c| is_word(c)) {
                continue;
            }
            if pat.family && other_code(l, i, end, pat.p == "mã") {
                continue;
            }
            if pat.p == "コード" && NOT_BEFORE_KODO.iter().any(|x| ends_with_chars(l, i, x)) {
                continue;
            }
            out.push(Span { start: i, end });
        }
        if free_before {
            for k in SHORT_KEYWORDS {
                if let Some(end) = match_at(s, i, k) {
                    if !s.get(end).is_some_and(|&c| is_word(c)) {
                        out.push(Span { start: i, end });
                    }
                }
            }
        }
    }
    out
}

/// A run of digits and the separators inside it ("2025-11-06", "12:30", "1,234").
struct Chain {
    start: usize,
    end: usize,
    text: String,
}

fn is_run(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn chains(s: &[char]) -> Vec<Chain> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.len() {
        if !s[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        loop {
            while i < s.len() && s[i].is_ascii_digit() {
                i += 1;
            }
            let sep = matches!(s.get(i), Some('-' | '\u{2010}' | '\u{2011}' | '\u{2013}' | '.' | '/' | ':' | ','));
            if sep && s.get(i + 1).is_some_and(char::is_ascii_digit) {
                i += 1;
            } else {
                break;
            }
        }
        out.push(Chain { start, end: i, text: s[start..i].iter().collect() });
    }
    out
}

struct Digits {
    digits: String,
    start: usize,
    end: usize,
}

/// What could be a code: 4 to 8 digits in a run, or two groups of 3 or of 4 split by a hyphen
/// or a space. Dates, times, decimals, years and longer numbers are not.
fn numbers(s: &[char]) -> Vec<Digits> {
    let c = chains(s);
    let apart = |a: &Chain, b: &Chain| b.start == a.end + 1 && matches!(s[a.end], ' ' | '\u{a0}' | '\u{202f}');
    // Two runs one space apart, the second of 3 or more digits ("7700 900123").
    let beside = |a: &Chain, b: &Chain, long: &Chain| is_run(&a.text) && is_run(&b.text) && apart(a, b) && long.text.len() >= 3;
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let cur = &c[i];
        let (prev, next, after) = (i.checked_sub(1).map(|k| &c[k]), c.get(i + 1), c.get(i + 2));
        if is_run(&cur.text) {
            let len = cur.text.len();
            // "123 456" / "1234 5678": two runs of the same length one space apart, not in a longer row.
            let pair = next.filter(|n| {
                (len == 3 || len == 4)
                    && is_run(&n.text)
                    && n.text.len() == len
                    && apart(cur, n)
                    && !prev.is_some_and(|p| is_run(&p.text) && apart(p, cur))
                    && !after.is_some_and(|a| is_run(&a.text) && apart(n, a))
            });
            if let Some(n) = pair {
                out.push(Digits { digits: format!("{}{}", cur.text, n.text), start: cur.start, end: n.end });
                i += 2;
                continue;
            }
            let year = len == 4 && (cur.text.starts_with("19") || cur.text.starts_with("20"));
            // A run beside another of 3 or more digits is a phone number or the like; "482913 10 min" is not.
            let phone = prev.is_some_and(|p| beside(p, cur, p)) || next.is_some_and(|n| beside(cur, n, n));
            if (4..=8).contains(&len) && !year && !phone {
                out.push(Digits { digits: cur.text.clone(), start: cur.start, end: cur.end });
            }
        } else {
            let parts: Vec<&str> = cur.text.split(['-', '\u{2010}', '\u{2011}', '\u{2013}']).collect();
            if let [a, b] = parts[..] {
                if is_run(a) && is_run(b) && a.len() == b.len() && (a.len() == 3 || a.len() == 4) {
                    out.push(Digits { digits: format!("{a}{b}"), start: cur.start, end: cur.end });
                }
            }
        }
        i += 1;
    }
    out
}

/// A currency sign or word right before the number ("$1234", "Rs. 5000", "#12345").
fn sign_before(b: &[char]) -> bool {
    let mut end = b.len();
    if end > 0 && b[end - 1].is_whitespace() {
        end -= 1;
    }
    let Some(&last) = end.checked_sub(1).map(|k| &b[k]) else { return false };
    if "#№$€£¥₹₩₽+".contains(last) || (last == '°' && end >= 2 && b[end - 2] == 'n') {
        return true;
    }
    let (word_end, dotted) = if last == '.' { (end - 1, true) } else { (end, false) };
    let word = word_before(b, word_end);
    word == "rs" || (!dotted && matches!(word.as_str(), "inr" | "usd" | "eur" | "gbp" | "aed" | "sar"))
}

/// An order, invoice, phone ... number: the word before it, past `no.` and separators.
fn labelled_before(b: &[char]) -> bool {
    let strip = |mut end: usize, set: &str| {
        while end > 0 && (b[end - 1].is_whitespace() || set.contains(b[end - 1])) {
            end -= 1;
        }
        end
    };
    let end = strip(b.len(), ".:#№°：-");
    if NOT_BEFORE_NUMBER_SCRIPT.iter().any(|x| ends_with_chars(b, end, x)) {
        return true;
    }
    let word = word_before(b, end);
    if NOT_BEFORE_NUMBER.contains(&word.as_str()) {
        return true;
    }
    if !word.is_empty() && (FILLER.contains(&word.as_str()) || word.starts_with("num")) {
        let end = strip(end - word.chars().count(), ".:-");
        return NOT_BEFORE_NUMBER.contains(&word_before(b, end).as_str());
    }
    false
}

/// A currency, a percentage or a unit right after the number.
fn currency_after(a: &[char]) -> bool {
    const CODES: &[&str] = &[
        "usd", "eur", "gbp", "jpy", "cny", "rmb", "rub", "inr", "brl", "chf", "cad", "aud", "krw", "mxn", "vnd", "vnđ",
    ];
    const WORDS: &[&str] = &[
        "euro", "euros", "dollar", "dollars", "pound", "pounds", "yen", "rupee", "rupees", "reais", "dólares", "руб",
        "đ", "đồng", "dong",
    ];
    let a = if a.first().is_some_and(|c| c.is_whitespace()) { &a[1..] } else { a };
    let Some(&first) = a.first() else { return false };
    if "%‰$€£¥₹₩₽°元块円원₫".contains(first) {
        return true;
    }
    let word = word_at(a, 0).0;
    CODES.contains(&word.as_str()) || WORDS.contains(&word.as_str()) || word.starts_with("рубл")
}

fn plausible(s: &[char], l: &[char], n: &Digits) -> bool {
    let before = &l[n.start.saturating_sub(24)..n.start];
    let after = &l[n.end..(n.end + 12).min(l.len())];
    let letter_before = n.start > 0 && s[n.start - 1].is_ascii_alphabetic();
    let letter_after = s.get(n.end).is_some_and(char::is_ascii_alphabetic);
    !letter_before && !letter_after && !sign_before(before) && !labelled_before(before) && !currency_after(after)
}

/// The one-time code in a notification's text (title and body joined), digits only, or `None`.
/// Needs a keyword within [`REACH`] characters; with several numbers the one nearest a keyword wins.
pub fn find_otp(text: &str) -> Option<String> {
    let s: Vec<char> = text.chars().take(MAX_TEXT).map(plain).collect();
    let l: Vec<char> = s.iter().copied().map(lower).collect();
    let keys = keywords(&s, &l);
    if keys.is_empty() {
        return None;
    }
    let mut best: Option<(usize, String)> = None;
    for n in numbers(&s) {
        if !plausible(&s, &l, &n) {
            continue;
        }
        let gap = keys
            .iter()
            .map(|k| n.start.saturating_sub(k.end).max(k.start.saturating_sub(n.end)))
            .min()
            .unwrap_or(usize::MAX);
        if gap <= REACH && best.as_ref().is_none_or(|(g, _)| gap < *g) {
            best = Some((gap, n.digits));
        }
    }
    best.map(|(_, d)| d)
}

#[cfg(test)]
mod tests {
    use super::find_otp;

    fn found(cases: &[(&str, &str)]) {
        for (text, code) in cases {
            assert_eq!(find_otp(text).as_deref(), Some(*code), "{text}");
        }
    }

    fn none(texts: &[&str]) {
        for text in texts {
            assert_eq!(find_otp(text), None, "{text}");
        }
    }

    #[test]
    fn english_messages() {
        found(&[
            ("Your verification code is 482913", "482913"),
            ("482913 is your Microsoft account security code", "482913"),
            ("G-123456 is your Google verification code.", "123456"),
            ("Your Uber code is 1234", "1234"),
            ("Login code: 12345. Do not give this code to anyone.", "12345"),
            ("Your one-time passcode is 12345678", "12345678"),
            ("Use one time password 654321 to authorise the payment of EUR 50.00", "654321"),
            ("Your OTP is 654321", "654321"),
            ("Amazon: 123456 is your OTP. Don't share it", "123456"),
            ("Your PIN is 4821", "4821"),
            ("Use 482913 to verify your account", "482913"),
            ("Your Apple Account Code is: 482913.", "482913"),
            ("Enter 2FA code 305912 within 5 minutes", "305912"),
            ("Your code is 482913 2 minutes", "482913"),
            ("Code: 482913 Valid 10 min", "482913"),
        ]);
    }

    #[test]
    fn vietnamese_messages() {
        found(&[
            ("Mã OTP của bạn là 482913", "482913"),
            ("Mã xác thực: 1234. Không chia sẻ mã này", "1234"),
            ("Ma OTP cua ban la 123456", "123456"),
            ("Mã xác nhận đăng nhập của bạn là 55667788", "55667788"),
            ("Ma xac thuc 482913", "482913"),
            ("Vietcombank: Ma OTP giao dich 900123 co hieu luc trong 3 phut", "900123"),
        ]);
        none(&[
            "Mã đơn hàng 12345678 đã được giao",
            "Mã giảm giá 482913 cho đơn tiếp theo",
            "Mã khuyến mãi 123456",
            "Mã bưu chính 70000",
            "Mã vận đơn 482913",
            "Gọi 0909 123456 để nhận mã",
        ]);
    }

    #[test]
    fn grouped_digits_give_the_plain_code() {
        found(&[
            ("123-456 is your WhatsApp code", "123456"),
            ("Use 123 456 as your Acme code", "123456"),
            ("Your code is 1234-5678", "12345678"),
            ("Your code is 1234 5678", "12345678"),
            ("Your code is 123 456", "123456"),
            ("Your code is 123\u{2011}456", "123456"),
        ]);
    }

    #[test]
    fn other_languages() {
        found(&[
            ("Il tuo codice di verifica è 482913", "482913"),
            ("Codice monouso: 91827364", "91827364"),
            ("Tu código de verificación es 482913", "482913"),
            ("Tu contraseña de un solo uso es 482913", "482913"),
            ("Votre code de vérification est 482913", "482913"),
            ("Votre code à usage unique : 4829", "4829"),
            ("Ihr Bestätigungscode lautet 482913", "482913"),
            ("Dein Code: 482913", "482913"),
            ("Dein Einmalpasswort 123456", "123456"),
            ("Seu código de verificação é 482913", "482913"),
            ("Sua senha de uso único é 123456", "123456"),
            ("Ваш код подтверждения: 482913", "482913"),
            ("Никому не сообщайте код 4829", "4829"),
            ("【某某】您的验证码是482913，5分钟内有效。", "482913"),
            ("您的验证码为：482913", "482913"),
            ("認証コードは482913です", "482913"),
            ("【銀行】ワンタイムパスワード：12345678", "12345678"),
            ("[Web발신] 인증번호 [482913]를 입력해 주세요", "482913"),
            ("رمز التحقق الخاص بك هو 482913", "482913"),
            ("आपका ओटीपी 482913 है", "482913"),
        ]);
    }

    #[test]
    fn digits_of_other_scripts() {
        found(&[
            ("認証コード：４８２９１３", "482913"),
            ("رمز التحقق هو ٤٨٢٩١٣", "482913"),
            ("كود التأكيد ۱۲۳۴۵۶", "123456"),
            ("आपका सत्यापन कोड ४८२९१३", "482913"),
        ]);
    }

    #[test]
    fn no_keyword_no_code() {
        none(&[
            "Your order 482913 has shipped",
            "Meeting at 14:30 in room 1234",
            "Lunch? Call me on 07700900123",
            "Invoice 12345678 is due",
            "482913",
            "",
            "Hello",
            "Your verification code is coming soon",
            "وصل طلبك رقم 482913 اليوم",
        ]);
    }

    #[test]
    fn the_nearest_number_to_a_keyword_wins() {
        found(&[
            ("Reach 998877 or use your code 5521", "5521"),
            ("Order 77421 shipped. Your code is 5521.", "5521"),
            ("Your verification code for order 12345678 is 482913", "482913"),
            ("Your PIN is 1234 and your code is 567890", "1234"),
            ("Code 482913. Do not share. Code 111222", "482913"),
        ]);
    }

    #[test]
    fn years_dates_and_times_are_not_codes() {
        none(&[
            "Release code name 2025",
            "Verification code expires 2025-11-06",
            "Your code is valid until 06/11/2025",
            "Your code expires at 12:30",
            "Code review at 10:45:30",
            "The code freeze starts 12.11.2025",
        ]);
    }

    #[test]
    fn amounts_percentages_and_units_are_not_codes() {
        none(&[
            "Code: charged $1234",
            "Verification: 5000 EUR charged",
            "Your code costs 1234€",
            "Verification progress 5000%",
            "Code 99,99 EUR",
            "Passcode 1234.56",
            "Your code is worth 1,234,567 points",
            "Verification code for 5000 USD",
            "验证码 2000元",
        ]);
    }

    #[test]
    fn phone_order_and_tracking_numbers_are_not_codes() {
        none(&[
            "Verification call from +44 7700 900123",
            "Call code 555-1234",
            "Your code: 555-123-4567",
            "Your code is 123456789012",
            "Tracking code 1Z999AA10123456784",
            "Your order number 12345678 (code received)",
            "Booking code, ref 87654321",
            "Phone 1234 5678, ask for the code",
            "Code AB123456",
            "Code 123456abc",
            "Code review: PR #12345",
            "Code for ticket no. 482913",
        ]);
    }

    #[test]
    fn codes_of_another_kind_are_not_one_time_codes() {
        none(&[
            "Postal code 75001",
            "Zip code 90210",
            "Promo code 482913",
            "Discount code 123456 at checkout",
            "Error code 40401",
            "Exit code 12345",
            "Gutschein-Code 123456",
            "Code postal 75001",
            "Código postal 28001",
            "Codice fiscale 12345678",
            "Código de descuento 482913",
        ]);
    }

    #[test]
    fn four_to_eight_digits_in_one_group_or_two_equal_ones() {
        none(&[
            "Your code is 123",
            "Your code is 12 34 56",
            "Your code is 12-34-56",
            "Your code is 1234 567",
            "Your code is 1234 5678 9012",
        ]);
        assert_eq!(find_otp("Your code is 12345678").as_deref(), Some("12345678"));
        assert_eq!(find_otp("Your code is 1234").as_deref(), Some("1234"));
    }

    #[test]
    fn the_keyword_must_be_close() {
        let far = format!("Your code{} 482913", " and a lot of other words in between".repeat(3));
        assert_eq!(find_otp(&far), None);
        let near = format!("Your code is {} 482913", "x".repeat(20));
        assert_eq!(find_otp(&near).as_deref(), Some("482913"));
    }

    #[test]
    fn very_long_text_neither_breaks_nor_slows() {
        let long = "word ".repeat(200_000);
        let t = std::time::Instant::now();
        assert_eq!(find_otp(&format!("{long} your code is 482913")), None);
        assert_eq!(find_otp(&format!("your code is 482913 {long}")).as_deref(), Some("482913"));
        assert_eq!(find_otp(&format!("{} code", "1".repeat(100_000))), None);
        assert_eq!(find_otp(&format!("code {}", "1 ".repeat(100_000))), None);
        assert_eq!(find_otp(&"verif".repeat(50_000)), None);
        assert!(t.elapsed() < std::time::Duration::from_millis(500), "{:?}", t.elapsed());
    }

    #[test]
    fn line_breaks_and_tabs_between_keyword_and_digits() {
        found(&[("Your code is\n482913", "482913"), ("Verification code\t482913", "482913")]);
    }

    #[test]
    fn an_amount_or_another_number_next_to_a_keyword_is_not_the_code() {
        found(&[
            ("Your OTP for txn of Rs 5000 is 482913", "482913"),
            ("Your OTP for txn of Rs. 5000 is 482913", "482913"),
            ("OTP for INR 5000 at Amazon is 482913", "482913"),
        ]);
        none(&[
            "Verify your account. Order total 1299",
            "Authentication failed for user 10234",
            "Room 4521, verified check-in",
            "Your PIN was changed on 12/03/2026 at 1530",
        ]);
    }

    #[test]
    fn short_keywords_are_upper_case_words() {
        // "pin" and "tan" are ordinary words in lower case.
        none(&["I will pin 4821 later", "a tan 1234 colour"]);
        found(&[("TAN: 482913", "482913")]);
    }
}
