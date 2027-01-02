use crate::xml::Node;

pub(crate) fn omml_to_script(node: &Node) -> String {
    let mut out = String::new();
    emit_node(node, &mut out, 0);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn emit_node(node: &Node, out: &mut String, depth: usize) {
    if depth > 48 {
        return;
    }
    match node.name.as_str() {
        "oMathPara" => {
            let exprs: Vec<&Node> = node.all("oMath").collect();
            if exprs.len() <= 1 {
                for child in exprs {
                    emit_node(child, out, depth + 1);
                }
            } else {
                out.push_str("pile { ");
                for (idx, child) in exprs.iter().enumerate() {
                    if idx > 0 {
                        out.push_str(" # ");
                    }
                    emit_node(child, out, depth + 1);
                }
                out.push_str(" } ");
            }
        }
        "oMath" | "e" | "num" | "den" | "sup" | "sub" | "deg" | "lim" | "fName" | "box"
        | "borderBox" | "phant" => {
            for child in &node.children {
                emit_node(child, out, depth + 1);
            }
        }
        "f" => {
            let no_bar = node
                .first("fPr")
                .and_then(|p| p.first("type"))
                .and_then(|t| t.attr("val"))
                == Some("noBar");
            let op = if no_bar { "atop" } else { "over" };
            let num = child_script(node.first("num"), depth + 1);
            let den = child_script(node.first("den"), depth + 1);
            out.push_str(&format!("{{{num}}} {op} {{{den}}} "));
        }
        "rad" => {
            let deg_hide = node
                .first("radPr")
                .and_then(|p| p.first("degHide"))
                .and_then(|d| d.attr("val"))
                .is_some_and(|v| v == "1" || v == "true" || v == "on");
            let deg = if deg_hide {
                String::new()
            } else {
                child_script(node.first("deg"), depth + 1)
            };
            let body = child_script(node.first("e"), depth + 1);
            if deg.is_empty() {
                out.push_str(&format!("sqrt {{{body}}} "));
            } else {
                out.push_str(&format!("root {{{deg}}} of {{{body}}} "));
            }
        }
        "sSup" => {
            let base = child_script(node.first("e"), depth + 1);
            let sup = child_script(node.first("sup"), depth + 1);
            out.push_str(&format!("{{{base}}}^{{{sup}}} "));
        }
        "sSub" => {
            let base = child_script(node.first("e"), depth + 1);
            let sub = child_script(node.first("sub"), depth + 1);
            out.push_str(&format!("{{{base}}}_{{{sub}}} "));
        }
        "sSubSup" => {
            let base = child_script(node.first("e"), depth + 1);
            let sub = child_script(node.first("sub"), depth + 1);
            let sup = child_script(node.first("sup"), depth + 1);
            out.push_str(&format!("{{{base}}}_{{{sub}}}^{{{sup}}} "));
        }
        "sPre" => {
            let base = child_script(node.first("e"), depth + 1);
            let sub = child_script(node.first("sub"), depth + 1);
            let sup = child_script(node.first("sup"), depth + 1);
            out.push_str(&format!("{{}}_{{{sub}}}^{{{sup}}} {{{base}}} "));
        }
        "nary" => {
            let chr = node
                .first("naryPr")
                .and_then(|p| p.first("chr"))
                .and_then(|c| c.attr("val"))
                .unwrap_or("∫");
            let op = match chr {
                "∑" | "Σ" => "sum",
                "∏" | "Π" => "prod",
                "∐" => "coprod",
                "∬" => "dint",
                "∭" => "tint",
                "∮" | "∯" | "∰" => "oint",
                "⋃" | "∪" => "union",
                "⋂" | "∩" => "inter",
                _ => "int",
            };
            let sub = child_script(node.first("sub"), depth + 1);
            let sup = child_script(node.first("sup"), depth + 1);
            let body = child_script(node.first("e"), depth + 1);
            out.push_str(op);
            if !sub.is_empty() {
                out.push_str(&format!(" from {{{sub}}}"));
            }
            if !sup.is_empty() {
                out.push_str(&format!(" to {{{sup}}}"));
            }
            if !body.is_empty() {
                out.push_str(&format!(" {{{body}}}"));
            }
            out.push(' ');
        }
        "d" => {
            let dpr = node.first("dPr");
            let beg = dpr
                .and_then(|p| p.first("begChr"))
                .and_then(|c| c.attr("val"))
                .unwrap_or("(");
            let end = dpr
                .and_then(|p| p.first("endChr"))
                .and_then(|c| c.attr("val"))
                .unwrap_or(")");
            let sep = dpr
                .and_then(|p| p.first("sepChr"))
                .and_then(|c| c.attr("val"))
                .unwrap_or("|");
            let beg_tok = fence_token(beg);
            let end_tok = fence_token(end);
            out.push_str(&format!("left {beg_tok} "));
            let elems: Vec<&Node> = node.all("e").collect();
            for (idx, elem) in elems.iter().enumerate() {
                if idx > 0 && !sep.is_empty() {
                    emit_text(sep, out);
                    out.push(' ');
                }
                emit_node(elem, out, depth + 1);
            }
            out.push_str(&format!(" right {end_tok} "));
        }
        "m" => {
            out.push_str("matrix { ");
            let rows: Vec<&Node> = node.all("mr").collect();
            for (r_idx, row) in rows.iter().enumerate() {
                if r_idx > 0 {
                    out.push_str(" # ");
                }
                let cells: Vec<&Node> = row.all("e").collect();
                for (c_idx, cell) in cells.iter().enumerate() {
                    if c_idx > 0 {
                        out.push_str(" & ");
                    }
                    emit_node(cell, out, depth + 1);
                }
            }
            out.push_str(" } ");
        }
        "eqArr" => {
            out.push_str("pile { ");
            let elems: Vec<&Node> = node.all("e").collect();
            for (idx, elem) in elems.iter().enumerate() {
                if idx > 0 {
                    out.push_str(" # ");
                }
                emit_node(elem, out, depth + 1);
            }
            out.push_str(" } ");
        }
        "func" => {
            let name = child_script(node.first("fName"), depth + 1);
            let body = child_script(node.first("e"), depth + 1);
            out.push_str(&format!("{name} {{{body}}} "));
        }
        "limLow" => {
            let base = child_script(node.first("e"), depth + 1);
            let lim = child_script(node.first("lim"), depth + 1);
            if base == "lim" {
                out.push_str(&format!("lim from {{{lim}}} "));
            } else {
                out.push_str(&format!("{{{base}}}_{{{lim}}} "));
            }
        }
        "limUpp" => {
            let base = child_script(node.first("e"), depth + 1);
            let lim = child_script(node.first("lim"), depth + 1);
            out.push_str(&format!("{{{base}}}^{{{lim}}} "));
        }
        "acc" => {
            let chr = node
                .first("accPr")
                .and_then(|p| p.first("chr"))
                .and_then(|c| c.attr("val"))
                .unwrap_or("^");
            let cmd = match chr {
                "~" | "\u{0303}" => "tilde",
                "→" | "\u{20D7}" => "vec",
                "¯" | "\u{0304}" | "\u{0305}" => "bar",
                "˙" | "\u{0307}" => "dot",
                "¨" | "\u{0308}" => "ddot",
                "´" | "\u{0301}" => "acute",
                "`" | "\u{0300}" => "grave",
                "ˇ" | "\u{030C}" => "check",
                _ => "hat",
            };
            let body = child_script(node.first("e"), depth + 1);
            out.push_str(&format!("{cmd} {{{body}}} "));
        }
        "bar" => {
            let pos = node
                .first("barPr")
                .and_then(|p| p.first("pos"))
                .and_then(|p| p.attr("val"));
            let cmd = if pos == Some("bot") { "under" } else { "bar" };
            let body = child_script(node.first("e"), depth + 1);
            out.push_str(&format!("{cmd} {{{body}}} "));
        }
        "groupChr" => {
            let pos = node
                .first("groupChrPr")
                .and_then(|p| p.first("pos"))
                .and_then(|p| p.attr("val"));
            let body = child_script(node.first("e"), depth + 1);
            if pos == Some("top") {
                out.push_str(&format!("bar {{{body}}} "));
            } else {
                out.push_str(&format!("under {{{body}}} "));
            }
        }
        "r" => {
            let rpr = node.first("rPr");
            let normal = rpr.and_then(|p| p.first("nor")).is_some();
            let sty = rpr.and_then(|p| p.first("sty")).and_then(|s| s.attr("val"));
            let mut text = String::new();
            for child in &node.children {
                if child.name == "t" {
                    text.push_str(&child.all_text());
                }
            }
            if text.is_empty() {
                return;
            }
            if normal {
                let escaped = text.replace('"', "'");
                out.push_str(&format!("\"{escaped}\" "));
                return;
            }
            let prefix = match sty {
                Some("b") | Some("bi") => Some("bold"),
                Some("p") => Some("rm"),
                _ => None,
            };
            if let Some(p) = prefix {
                out.push_str(p);
                out.push_str(" { ");
                emit_text(&text, out);
                out.push_str(" } ");
            } else {
                emit_text(&text, out);
                out.push(' ');
            }
        }
        _ => {}
    }
}

fn child_script(node: Option<&Node>, depth: usize) -> String {
    let Some(n) = node else {
        return String::new();
    };
    let mut buf = String::new();
    emit_node(n, &mut buf, depth);
    buf.trim().to_string()
}

fn fence_token(ch: &str) -> &'static str {
    match ch {
        "" => "none",
        "(" => "(",
        ")" => ")",
        "[" => "[",
        "]" => "]",
        "{" => "{",
        "}" => "}",
        "|" => "|",
        "‖" => "dvert",
        "⟨" | "<" => "langle",
        "⟩" | ">" => "rangle",
        "⌊" => "lfloor",
        "⌋" => "rfloor",
        "⌈" => "lceil",
        "⌉" => "rceil",
        _ => "(",
    }
}

fn emit_text(text: &str, out: &mut String) {
    let mut word = String::new();
    let flush_word = |w: &mut String, out: &mut String| {
        if w.is_empty() {
            return;
        }
        out.push_str(w);
        out.push(' ');
        w.clear();
    };
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            word.push(ch);
            continue;
        }
        flush_word(&mut word, out);
        if ch.is_whitespace() {
            continue;
        }
        if let Some(mapped) = map_symbol(ch) {
            out.push_str(mapped);
            out.push(' ');
        } else {
            match ch {
                '{' => out.push_str("left { right none "),
                '}' => out.push_str("left none right } "),
                '#' | '&' | '^' | '_' | '~' | '`' | '"' => {
                    out.push('"');
                    out.push(if ch == '"' { '\'' } else { ch });
                    out.push_str("\" ");
                }
                _ => {
                    out.push(ch);
                    out.push(' ');
                }
            }
        }
    }
    flush_word(&mut word, out);
}

fn map_symbol(ch: char) -> Option<&'static str> {
    let s = match ch {
        '−' => "-",
        '×' => "times",
        '÷' => "div",
        '±' => "pm",
        '∓' => "mp",
        '⋅' | '·' => "cdot",
        '∘' => "circ",
        '≤' => "leq",
        '≥' => "geq",
        '≠' => "neq",
        '≈' => "approx",
        '∼' => "sim",
        '≃' => "simeq",
        '≡' => "equiv",
        '≅' => "cong",
        '≪' => "ll",
        '≫' => "gg",
        '∈' => "in",
        '∉' => "notin",
        '∋' => "ni",
        '⊂' => "subset",
        '⊃' => "supset",
        '⊆' => "subseteq",
        '⊇' => "supseteq",
        '∪' => "cup",
        '∩' => "cap",
        '∧' => "wedge",
        '∨' => "vee",
        '⊕' => "oplus",
        '⊗' => "otimes",
        '∝' => "propto",
        '⊥' => "perp",
        '∥' => "parallel",
        '∞' => "inf",
        '⋯' => "cdots",
        '…' => "ldots",
        '⋮' => "vdots",
        '⋱' => "ddots",
        '′' => "prime",
        '″' => "dprime",
        '∠' => "angle",
        '△' => "triangle",
        '∀' => "forall",
        '∃' => "exists",
        '∂' => "partial",
        '∇' => "nabla",
        '∅' => "emptyset",
        '∴' => "therefore",
        '∵' => "because",
        '°' => "deg",
        'ℏ' => "hbar",
        'ℓ' => "ell",
        'ℵ' => "aleph",
        '¬' => "neg",
        '→' => "rarrow",
        '⇒' => "RARROW",
        '←' => "larrow",
        '⇐' => "LARROW",
        '↔' => "lrarrow",
        '⇔' => "LRARROW",
        '↑' => "uarrow",
        '⇑' => "UARROW",
        '↓' => "darrow",
        '⇓' => "DARROW",
        '↦' => "mapsto",
        'α' => "alpha",
        'β' => "beta",
        'γ' => "gamma",
        'δ' => "delta",
        'ε' => "epsilon",
        'ϵ' => "varepsilon",
        'ζ' => "zeta",
        'η' => "eta",
        'θ' => "theta",
        'ϑ' => "vartheta",
        'ι' => "iota",
        'κ' => "kappa",
        'λ' => "lambda",
        'μ' => "mu",
        'ν' => "nu",
        'ξ' => "xi",
        'π' => "pi",
        'ϖ' => "varpi",
        'ρ' => "rho",
        'σ' => "sigma",
        'ς' => "varsigma",
        'τ' => "tau",
        'υ' => "upsilon",
        'φ' => "phi",
        'ϕ' => "varphi",
        'χ' => "chi",
        'ψ' => "psi",
        'ω' => "omega",
        'Α' => "Alpha",
        'Β' => "Beta",
        'Γ' => "Gamma",
        'Δ' => "Delta",
        'Ε' => "Epsilon",
        'Ζ' => "Zeta",
        'Η' => "Eta",
        'Θ' => "Theta",
        'Ι' => "Iota",
        'Κ' => "Kappa",
        'Λ' => "Lambda",
        'Μ' => "Mu",
        'Ν' => "Nu",
        'Ξ' => "Xi",
        'Π' => "Pi",
        'Ρ' => "Rho",
        'Σ' => "Sigma",
        'Τ' => "Tau",
        'Υ' => "Upsilon",
        'Φ' => "Phi",
        'Χ' => "Chi",
        'Ψ' => "Psi",
        'Ω' => "Omega",
        _ => return None,
    };
    Some(s)
}
