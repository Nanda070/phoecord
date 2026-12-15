#![cfg(all(feature = "file", desktop_locators))]
use phoecord_sigs::{
    file::BinaryFile,
    index::{Index, Isa},
    locate::{gpui, views},
};

#[test]
fn probe() {
    let Some(exe) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        return;
    };
    let name = std::path::Path::new(&exe).display().to_string();
    let data = std::fs::read(&exe).unwrap();
    let parsed = BinaryFile::parse(&name, &data).unwrap();
    let image = parsed.image();
    let ix = Index::new(image, Isa::Aarch64);
    let g = gpui::gpui(&ix).unwrap();
    println!("into_any {:#x}", g.div_into_any);
    match views::views(&ix) {
        Ok(v) => {
            println!("views: {} entries, {} unnamed, cached {:#x}", v.entries.len(), v.unnamed.len(), v.cached);
            for e in &v.entries {
                println!("  {} {} {:#x}", e.name, e.entity, e.render);
            }
        }
        Err(e) => println!("views err {e}"),
    }
    for t in ["discord_desktop::app::DiscordApp", "discord_desktop::ui::user_panel::PanelView", "discord_desktop_workspace::nav::layer_host::LayerHost"] {
        let hits = ix.text(t.as_bytes());
        println!("{t}: {} text hits", hits.len());
        for h in &hits {
            let loads = ix.loads_of(*h..*h + 1);
            println!("   hit {h:#x}: {} loads", loads.len());
            for (site, _) in &loads {
                let Some(func) = ix.function(*site) else { println!("     site {site:#x}: no function"); continue; };
                println!("     site {site:#x}: func {:#x} size {:#x}", func.start, func.size());
                for vt in func.loads() {
                    let read = |at: usize| image.read_usize(vt.checked_add(at)?);
                    let (a, b, c) = (read(8), read(16), read(32));
                    let Some(w) = c else { continue };
                    let isf = image.is_function(w);
                    if !isf { continue; }
                    let wf = ix.func(w);
                    let (wsize, borrows) = match &wf { Ok(wf) => (wf.size(), wf.loads().into_iter().filter_map(|at| ix.location_at(at)).count()), Err(_) => (0, 0) };
                    println!("       vt {vt:#x}: size {a:x?} align {b:x?} wrapper {w:#x} wsize {wsize:#x} borrows {borrows}");
                }
            }
        }
        println!("   candidates {:x?}", views::view_render_candidates(&ix, t.as_bytes(), g.div_into_any));
    }

    // callers of the overlay render thunk
    let thunk = 0x103f4d2a0usize;
    for lvl in 0..1 {
        let _ = lvl;
        let sites = ix.call_sites(thunk);
        println!("thunk {thunk:#x}: {} call sites", sites.len());
        for s in sites {
            if let Some(f) = ix.function(s) {
                let callers = f.callers();
                println!("   site {s:#x} in func {:#x} size {:#x}, {} callers", f.start, f.size(), callers.len());
                for c in callers.iter().take(8) {
                    println!("       caller {:#x} size {:#x}", c.start, c.size());
                }
            }
        }
    }

    for t in ["Build expired", "build-expiring-dismiss", "desktop_access_gate_blocked", "screen-reader-announce", "main-app-retry"] {
        let hits = ix.text(t.as_bytes());
        println!("TEXT {t}: {} hits", hits.len());
        for h in &hits {
            let loaders = ix.loaders(*h..*h + 1);
            for f in loaders.iter() {
                let callers = f.callers();
                println!("   hit {h:#x} loader {:#x} size {:#x} callers {:x?}", f.start, f.size(), callers.iter().map(|c| (c.start, c.size())).collect::<Vec<_>>());
            }
        }
    }

    // vtables whose call_mut (slot 4) is the DiscordApp render wrapper
    for want in [0x103784e74usize, 0x10366a2c4usize] {
        for seg in &image.segments {
            if seg.executable { continue; }
            for off in (0..seg.bytes.len().saturating_sub(8)).step_by(8) {
                let v = u64::from_le_bytes(seg.bytes[off..off + 8].try_into().unwrap()) as usize;
                if v == want {
                    let at = seg.addr + off;
                    println!("WRAPPER {want:#x} stored at {at:#x} (vtable base {:#x})", at - 32);
                    let vt = at - 32;
                    for (site, _) in ix.loads_of(vt..vt + 1) {
                        if let Some(f) = ix.function(site) { println!("   loaded in {:#x} size {:#x}", f.start, f.size()); 
                            for c in f.callers().iter().take(6) { println!("      caller {:#x} size {:#x}", c.start, c.size()); } }
                    }
                }
            }
        }
    }

    for (name, ty) in views::VIEW_TYPES {
        println!("VT {name}: {:x?}", views::view_render(&ix, ty.as_bytes(), g.div_into_any));
    }
    println!("APP {:x?}", phoecord_sigs::locate::app::app_render(&ix));

    let default = 0x106c6a5a0usize;
    let mut small = Vec::new();
    for site in ix.call_sites(default) {
        if let Some(f) = ix.function(site) {
            if f.size() <= 0x200 && f.calls().contains(&default) { small.push((f.start, f.size())); }
        }
    }
    small.sort(); small.dedup();
    println!("DEFAULT callers (small): {}", small.len());
    for (st, sz) in &small { println!("   {st:#x} size {sz:#x} callers {}", ix.call_sites(*st).len()); }

    let gl = phoecord_sigs::locate::gpui_layout::gpui_layouts(&ix, &g).unwrap();
    println!("IMG news {:x?}", phoecord_sigs::table::elements::image_new(&ix, &gl));
    println!("IMG builders {:x?}", phoecord_sigs::table::elements::image_builders(&ix, &gl));

    use phoecord_sigs::index::Op;
    for (st, _sz) in &small {
        let sites = ix.call_sites(*st);
        let mut hits = 0;
        let mut makers = Vec::new();
        for site in &sites {
            let Some(caller) = ix.function(*site) else { continue };
            let steps = caller.steps();
            let Some(at) = steps.iter().position(|s| s.at == *site) else { continue };
            let window = &steps[at.saturating_sub(10)..at];
            let Some(call) = window.iter().rposition(|s| matches!(s.op, Op::Call(_))) else { continue };
            let Op::Call(made) = window[call].op else { continue };
            let untouched = window[call + 1..].iter().all(|s| s.writes & 1 == 0);
            let id_len = window[call + 1..].iter().any(|s| matches!(s.op, Op::Imm { reg: 2, .. }));
            if untouched && id_len { hits += 1; makers.push(made); }
        }
        makers.sort(); makers.dedup();
        if hits >= 1 && sites.len() >= 2 {
            let mk: Vec<_> = makers.iter().map(|m| { let f = ix.func(*m).ok(); (format!("{m:#x}"), f.map(|f| (f.size(), f.calls().len()))) }).collect();
            println!("CAND {st:#x} sites {} hits {hits} makers {mk:?}", sites.len());
        }
    }

    let (any, size) = phoecord_sigs::locate::image::image_into_any(&ix).unwrap();
    println!("IA into_any {any:#x} size {size:#x}");
    let mut tally = std::collections::HashMap::<usize, usize>::new();
    for site in ix.call_sites(any) {
        let Some(caller) = ix.function(site) else { continue };
        let steps = caller.steps();
        let Some(at) = steps.iter().position(|s| s.at == site) else { continue };
        let window = &steps[at.saturating_sub(40)..at];
        for s in window { if let Op::Call(c) = s.op { *tally.entry(c).or_default() += 1; } }
    }
    let mut v: Vec<_> = tally.into_iter().collect();
    v.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
    println!("IA call sites {}", ix.call_sites(any).len());
    for (c, n) in v.iter().take(12) { println!("IA callee {c:#x} x{n} size {:#x}", ix.func(*c).map(|f| f.size()).unwrap_or(0)); }

    let mut exact = Vec::new();
    for (st, sz) in &small {
        let Ok(f) = ix.func(*st) else { continue };
        let mut top = 0isize;
        for step in f.steps() {
            match step.op {
                Op::Store { base, offset, size, .. } if base != 31 && base != 29 => top = top.max(offset + size as isize),
                Op::StorePair { base, offset, size, .. } if base != 31 && base != 29 => top = top.max(offset + 2 * size as isize),
                _ => {}
            }
        }
        if top == 0x320 { exact.push((*st, *sz, ix.call_sites(*st).len())); }
    }
    println!("EXACT {exact:x?}");

    println!("STYLE bytes {:#x}", gl.style.bytes);
    for (st, sz) in &small {
        let Ok(f) = ix.func(*st) else { continue };
        let steps = f.steps();
        let copies = steps.iter().any(|s| matches!(s.op, Op::Imm { reg: 2, value } if value as usize == gl.style.bytes));
        if !copies { continue; }
        let mut top = 0isize;
        for step in &steps {
            match step.op {
                Op::Store { base, offset, size, .. } if base != 31 && base != 29 => top = top.max(offset + size as isize),
                Op::StorePair { base, offset, size, .. } if base != 31 && base != 29 => top = top.max(offset + 2 * size as isize),
                _ => {}
            }
        }
        println!("COPY {st:#x} size {sz:#x} top {top:#x} callers {}", ix.call_sites(*st).len());
    }

    let new = 0x10556a718usize;
    let mut mk = std::collections::HashMap::<usize, usize>::new();
    for site in ix.call_sites(new) {
        let Some(caller) = ix.function(site) else { continue };
        let steps = caller.steps();
        let Some(at) = steps.iter().position(|s| s.at == site) else { continue };
        let window = &steps[at.saturating_sub(10)..at];
        let Some(call) = window.iter().rposition(|s| matches!(s.op, Op::Call(_))) else { continue };
        let Op::Call(made) = window[call].op else { continue };
        if window[call + 1..].iter().all(|s| s.writes & 1 == 0) { *mk.entry(made).or_default() += 1; }
    }
    let mut v: Vec<_> = mk.into_iter().collect();
    v.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
    for (m, n) in &v {
        let f = ix.func(*m).unwrap();
        let tags = f.steps().iter().any(|s| matches!(s.op, Op::Store { value: phoecord_sigs::index::Value::Imm(5), size: 8, .. }));
        println!("MAKER {m:#x} x{n} size {:#x} calls {} tag5 {tags}", f.size(), f.calls().len());
    }

    let mut mk2 = std::collections::HashMap::<usize, usize>::new();
    for site in ix.call_sites(new) {
        let Some(caller) = ix.function(site) else { continue };
        let steps = caller.steps();
        let Some(at) = steps.iter().position(|s| s.at == site) else { continue };
        let window = &steps[at.saturating_sub(12)..at];
        for (i, st) in window.iter().enumerate() {
            if let Op::Call(made) = st.op {
                if window[i + 1..].iter().all(|s| s.writes & 1 == 0) { *mk2.entry(made).or_default() += 1; }
            }
        }
    }
    let mut v: Vec<_> = mk2.into_iter().collect();
    v.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
    for (m, n) in &v {
        let Ok(f) = ix.func(*m) else { continue };
        let steps = f.steps();
        let five = steps.iter().any(|s| matches!(s.op, Op::Imm { value: 5, .. }));
        if f.size() <= 0x120 && five { println!("MAKER2 {m:#x} x{n} size {:#x} calls {}", f.size(), f.calls().len()); }
    }

    let has5 = |a: usize| -> bool { ix.func(a).map(|f| f.steps().iter().any(|s| matches!(s.op, Op::Imm { value: 5, .. }))).unwrap_or(false) };
    let mut mk3 = std::collections::HashMap::<usize, usize>::new();
    for site in ix.call_sites(new) {
        let Some(caller) = ix.function(site) else { continue };
        let steps = caller.steps();
        let Some(at) = steps.iter().position(|s| s.at == site) else { continue };
        let window = &steps[at.saturating_sub(12)..at];
        let Some(call) = window.iter().rposition(|s| matches!(s.op, Op::Call(_))) else { continue };
        let Op::Call(made) = window[call].op else { continue };
        if window[call + 1..].iter().all(|s| s.writes & 1 == 0) { *mk3.entry(made).or_default() += 1; }
    }
    for (m, n) in &mk3 {
        let Ok(f) = ix.func(*m) else { continue };
        let deep = f.calls().into_iter().any(|c| has5(c));
        if has5(*m) || deep { println!("MAKER3 {m:#x} x{n} size {:#x} calls {} own5 {} deep5 {}", f.size(), f.calls().len(), has5(*m), deep); }
    }

    let lay = phoecord_sigs::locate::gpui_layout::gpui_layouts(&ix, &g).unwrap();
    println!("IMG {:x?}", phoecord_sigs::locate::image::img_builders(&ix, lay.div.interactivity_size));
}
