//! Does showing the model the previous sentences help? `context_test <models dir>`
use std::sync::Arc;
use std::time::Instant;
use tinytranslate::{SharedCore, TranslateOptions, Translator};
fn main() {
    let d = std::env::args().nth(1).unwrap();
    let core = Arc::new(SharedCore::from_file(format!("{d}/core.ttpack")).unwrap());
    let cases: &[(&str, &str, &[&str])] = &[
        ("en", "ru", &["Anna is a great doctor.", "She lives in Berlin.", "I met her last year and was very surprised.", ]),
        ("en", "ru", &["I bought a new lamp yesterday.", "It is very bright.", "I put it next to the bed."]),
        ("en", "ru", &["We went to the river.", "The bank was steep and muddy."]),
        ("en", "ru", &["The table is old.", "It is broken."]),
        ("en", "ru", &["My sister called me this morning.", "Tired after work, went straight to bed.", "The doctor said it was fine."]),
        ("en", "ru", &["He plays baseball every day.", "Yesterday he lost his bat."]),
        ("en", "ru", &["Where did you put the key?", "I gave it to Maria.", "Did she lose it?"]),
        ("en", "de", &["The cat was hungry.", "It ate the fish.", "Then it fell asleep."]),
        ("en", "de", &["I found an old key.", "It is made of iron."]),
        ("en", "es", &["The house is new.", "It is very expensive."]),
        ("de", "ru", &["Die Lampe ist neu.", "Sie ist sehr hell."]),
        ("ru", "en", &["Мария пришла поздно.", "Забыла ключи дома.", "Пришлось звонить соседу."]),
        ("ru", "en", &["У меня новая машина.", "Она очень быстрая.", "Купил её в прошлом году."]),
        ("ru", "en", &["Мы подошли к старому замку.", "Замок был заперт."]),
        ("ru", "en", &["Мой брат работает врачом.", "Очень устаёт.", "Вчера вернулся в полночь."]),
    ];
    let mut cur = String::new();
    let mut tr: Option<Translator> = None;
    let mut t = [0f64; 4];
    let (mut n, mut lost) = (0, [0; 3]);
    for (s, g, lines) in cases {
        if cur != format!("{s}{g}") {
            let mut x = Translator::load_with_core(core.clone(), format!("{d}/{s}.ttpack"), format!("{d}/{s}_in.ttpack"), format!("{d}/{g}.ttpack"), format!("{d}/{g}_out.ttpack")).unwrap();
            x.set_threads(4);
            tr = Some(x);
            cur = format!("{s}{g}");
        }
        let tr = tr.as_ref().unwrap();
        println!("--- {s}->{g}");
        for i in 0..lines.len() {
            let from = i.saturating_sub(2);
            let ctx = lines[from..i].join(" ");
            let o = |h| TranslateOptions { is_html: h, ..Default::default() };
            let t0 = Instant::now();
            let alone = tr.translate_with_options(lines[i], o(false));
            t[0] += t0.elapsed().as_secs_f64();
            println!("SRC   {}\n  alone  {alone}", lines[i]);
            if i == 0 { continue; }
            n += 1;
            for (k, (src, html, sep)) in [
                (format!("{ctx}\n{}", lines[i]), false, "\n"),
                (format!("{ctx} <emoji doc-id=\"1\">#</emoji> {}", lines[i]), true, "<emoji doc-id=\"1\">#</emoji>"),
                (format!("{ctx} {}", lines[i]), false, "\u{0}"),
            ].iter().enumerate() {
                let t0 = Instant::now();
                let r = tr.translate_with_options(src, o(*html));
                t[k + 1] += t0.elapsed().as_secs_f64();
                if k < 2 && r.matches(sep).count() != 1 { lost[k] += 1; }
                println!("  {}  {}", ["nl    ", "marker", "joined"][k], r.replace('\n', " ⏎ ").replace("<emoji doc-id=\"1\">#</emoji>", "§"));
            }
        }
    }
    println!("n={n} lost separators nl={} marker={}; ms/phrase: alone {:.0} nl {:.0} marker {:.0} joined {:.0}", lost[0], lost[1], t[0] * 1e3 / (n + cases.len()) as f64, t[1] * 1e3 / n as f64, t[2] * 1e3 / n as f64, t[3] * 1e3 / n as f64);
}
