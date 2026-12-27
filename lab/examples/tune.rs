use astro_core::session::{Settings, Size};
use astro_lab::{Image, compare, stack};
fn main() {
    let set = |s: &str| {
        for k in ["BASE", "TOP", "LAMBDA", "LIMIT", "SPLINE", "FEW", "DROP", "FLOOR", "ROUNDS"] { unsafe { std::env::remove_var(k) } }
        for p in s.split_whitespace() { if let Some((k, v)) = p.split_once('=') { unsafe { std::env::set_var(k, v) } } }
    };
    let list = std::env::var("LIST").unwrap();
    let runs: Vec<(String, Box<dyn Fn(&astro_lab::Prepared) -> Image>)> = list.split(',').map(|s| {
        let s = s.trim().to_string();
        let t = s.clone();
        (s, Box::new(move |p: &astro_lab::Prepared| { set(&t); stack(p, &Settings { soft: t.contains("soft"), size: if t.contains("double") { Size::Double } else if t.contains("half") { Size::Half } else { Size::Full }, ..Settings::default() }) }) as Box<dyn Fn(&_) -> _>)
    }).collect();
    let refs: Vec<(&str, &dyn Fn(&astro_lab::Prepared) -> Image)> = runs.iter().map(|(n, f)| (n.as_str(), f.as_ref())).collect();
    compare(&refs);
}
