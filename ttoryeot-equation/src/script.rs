#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Cls {
    Ord,
    Bin,
    Rel,
    Open,
    Close,
    Punct,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FaceKind {
    Math,
    Italic,
    Text,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Face {
    pub kind: FaceKind,
    pub bold: bool,
}

impl Face {
    pub(super) const fn math() -> Self {
        Self {
            kind: FaceKind::Math,
            bold: false,
        }
    }

    pub(super) const fn italic() -> Self {
        Self {
            kind: FaceKind::Italic,
            bold: false,
        }
    }

    pub(super) const fn text() -> Self {
        Self {
            kind: FaceKind::Text,
            bold: false,
        }
    }

    pub(super) fn with_bold(self, bold: bool) -> Self {
        Self { bold, ..self }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Token<'a> {
    Word(&'a str),
    Number(&'a str),
    Sym(char),
    Text(&'a str),
    Quoted(&'a str),
    Open,
    Close,
    Sup,
    Sub,
    Amp,
    Row,
    Space(f32),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Key {
    Style(StyleWord),
    Structure(Structure),
    Symbol(char),
    Function(&'static str),
    BigOp(BigOp),
    Greek(Greek, bool),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum StyleWord {
    Roman,
    Italic,
    Bold,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Structure {
    Fraction(bool),
    Root,
    Of,
    Left,
    Right,
    Script(Side),
    Grid(GridKind),
    Accent(Accent),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Side {
    Sub,
    Sup,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum GridKind {
    Cases,
    Pile,
    Lpile,
    Rpile,
    Eqalign,
    Matrix,
    Pmatrix,
    Bmatrix,
    Dmatrix,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Accent {
    Overline,
    Underline,
    Vector,
    Mark(Mark),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Mark {
    Hat,
    Tilde,
    Dot,
    Ddot,
    Acute,
    Grave,
    Check,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum BigOp {
    Sum,
    Prod,
    Coprod,
    Union,
    Inter,
    Int,
    Dint,
    Tint,
    Oint,
    Lim,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Greek {
    Letter(char, char, u32),
    Variant(char, u32),
}

fn greek_named(name: &str) -> Option<Greek> {
    let hit = match name {
        "alpha" => Greek::Letter('α', 'Α', 0),
        "beta" => Greek::Letter('β', 'Β', 1),
        "gamma" => Greek::Letter('γ', 'Γ', 2),
        "delta" => Greek::Letter('δ', 'Δ', 3),
        "epsilon" => Greek::Letter('ε', 'Ε', 4),
        "zeta" => Greek::Letter('ζ', 'Ζ', 5),
        "eta" => Greek::Letter('η', 'Η', 6),
        "theta" => Greek::Letter('θ', 'Θ', 7),
        "iota" => Greek::Letter('ι', 'Ι', 8),
        "kappa" => Greek::Letter('κ', 'Κ', 9),
        "lambda" => Greek::Letter('λ', 'Λ', 10),
        "mu" => Greek::Letter('μ', 'Μ', 11),
        "nu" => Greek::Letter('ν', 'Ν', 12),
        "xi" => Greek::Letter('ξ', 'Ξ', 13),
        "omicron" => Greek::Letter('ο', 'Ο', 14),
        "pi" => Greek::Letter('π', 'Π', 15),
        "rho" => Greek::Letter('ρ', 'Ρ', 16),
        "sigma" => Greek::Letter('σ', 'Σ', 17),
        "tau" => Greek::Letter('τ', 'Τ', 18),
        "upsilon" => Greek::Letter('υ', 'Υ', 19),
        "phi" => Greek::Letter('φ', 'Φ', 20),
        "chi" => Greek::Letter('χ', 'Χ', 21),
        "psi" => Greek::Letter('ψ', 'Ψ', 22),
        "omega" => Greek::Letter('ω', 'Ω', 23),
        "vartheta" => Greek::Variant('ϑ', 0xE0BE),
        "varpi" => Greek::Variant('ϖ', 0xE0BF),
        "varsigma" => Greek::Variant('ς', 0xE0C0),
        "varphi" => Greek::Variant('ϕ', 0xE0C2),
        "varepsilon" => Greek::Variant('ϵ', 0xE10E),
        _ => return None,
    };
    Some(hit)
}

fn function_named(name: &str) -> Option<&'static str> {
    let hit = match name {
        "sin" => "sin",
        "cos" => "cos",
        "tan" => "tan",
        "cot" => "cot",
        "sec" => "sec",
        "csc" => "csc",
        "arcsin" => "arcsin",
        "arccos" => "arccos",
        "arctan" => "arctan",
        "sinh" => "sinh",
        "cosh" => "cosh",
        "tanh" => "tanh",
        "coth" => "coth",
        "log" => "log",
        "ln" => "ln",
        "lg" => "lg",
        "exp" => "exp",
        "det" => "det",
        "max" => "max",
        "min" => "min",
        "gcd" => "gcd",
        "lcm" => "lcm",
        "mod" => "mod",
        "dim" => "dim",
        "ker" => "ker",
        "hom" => "hom",
        "arg" => "arg",
        "sgn" => "sgn",
        _ => return None,
    };
    Some(hit)
}

macro_rules! symbols {
    ($($name:literal => $glyph:literal,)+) => {
        pub(super) const SYMBOLS: &[(&str, char)] = &[$(($name, $glyph)),+];

        fn symbol_named(name: &str) -> Option<char> {
            match name {
                $($name => Some($glyph),)+
                _ => None,
            }
        }
    };
}

symbols! {
    "times" => '×',
    "div" => '÷',
    "pm" => '±',
    "mp" => '∓',
    "cdot" => '⋅',
    "circ" => '∘',
    "bullet" => '∙',
    "cap" => '∩',
    "cup" => '∪',
    "wedge" => '∧',
    "vee" => '∨',
    "oplus" => '⊕',
    "otimes" => '⊗',
    "ominus" => '⊖',
    "odot" => '⊙',
    "uplus" => '⊎',
    "leq" => '≤',
    "le" => '≤',
    "geq" => '≥',
    "ge" => '≥',
    "neq" => '≠',
    "ne" => '≠',
    "approx" => '≈',
    "sim" => '∼',
    "simeq" => '≃',
    "equiv" => '≡',
    "cong" => '≅',
    "doteq" => '≐',
    "ll" => '≪',
    "gg" => '≫',
    "prec" => '≺',
    "succ" => '≻',
    "in" => '∈',
    "notin" => '∉',
    "ni" => '∋',
    "owns" => '∋',
    "subset" => '⊂',
    "supset" => '⊃',
    "subseteq" => '⊆',
    "supseteq" => '⊇',
    "propto" => '∝',
    "perp" => '⊥',
    "parallel" => '∥',
    "mapsto" => '↦',
    "inf" => '∞',
    "infty" => '∞',
    "cdots" => '⋯',
    "ldots" => '…',
    "vdots" => '⋮',
    "ddots" => '⋱',
    "prime" => '′',
    "dprime" => '″',
    "angle" => '∠',
    "triangle" => '△',
    "forall" => '∀',
    "exist" => '∃',
    "exists" => '∃',
    "partial" => '∂',
    "nabla" => '∇',
    "emptyset" => '∅',
    "therefore" => '∴',
    "because" => '∵',
    "deg" => '°',
    "centigrade" => '℃',
    "fahrenheit" => '℉',
    "hbar" => 'ℏ',
    "ell" => 'ℓ',
    "aleph" => 'ℵ',
    "dagger" => '†',
    "ddagger" => '‡',
    "box" => '□',
    "diamond" => '◇',
    "star" => '⋆',
    "neg" => '¬',
    "lnot" => '¬',
    "langle" => '⟨',
    "rangle" => '⟩',
    "vert" => '|',
    "dvert" => '‖',
    "lceil" => '⌈',
    "rceil" => '⌉',
    "lfloor" => '⌊',
    "rfloor" => '⌋',
}

fn arrow(name: &str) -> Option<(char, char)> {
    let hit = match name {
        "rarrow" | "rightarrow" => ('→', '⇒'),
        "larrow" | "leftarrow" => ('←', '⇐'),
        "lrarrow" => ('↔', '⇔'),
        "uarrow" => ('↑', '⇑'),
        "darrow" => ('↓', '⇓'),
        "udarrow" => ('↕', '⇕'),
        _ => return None,
    };
    Some(hit)
}

fn style_word(name: &str) -> Option<StyleWord> {
    let hit = match name {
        "rm" => StyleWord::Roman,
        "it" => StyleWord::Italic,
        "bold" => StyleWord::Bold,
        _ => return None,
    };
    Some(hit)
}

fn structure(name: &str) -> Option<Structure> {
    let hit = match name {
        "over" => Structure::Fraction(true),
        "atop" => Structure::Fraction(false),
        "sqrt" | "root" => Structure::Root,
        "of" => Structure::Of,
        "left" => Structure::Left,
        "right" => Structure::Right,
        "sub" | "from" => Structure::Script(Side::Sub),
        "sup" | "to" => Structure::Script(Side::Sup),
        "cases" => Structure::Grid(GridKind::Cases),
        "pile" => Structure::Grid(GridKind::Pile),
        "lpile" => Structure::Grid(GridKind::Lpile),
        "rpile" => Structure::Grid(GridKind::Rpile),
        "eqalign" => Structure::Grid(GridKind::Eqalign),
        "matrix" => Structure::Grid(GridKind::Matrix),
        "pmatrix" => Structure::Grid(GridKind::Pmatrix),
        "bmatrix" => Structure::Grid(GridKind::Bmatrix),
        "dmatrix" => Structure::Grid(GridKind::Dmatrix),
        "bar" | "overline" => Structure::Accent(Accent::Overline),
        "under" | "underline" => Structure::Accent(Accent::Underline),
        "vec" => Structure::Accent(Accent::Vector),
        "hat" => Structure::Accent(Accent::Mark(Mark::Hat)),
        "tilde" => Structure::Accent(Accent::Mark(Mark::Tilde)),
        "dot" => Structure::Accent(Accent::Mark(Mark::Dot)),
        "ddot" => Structure::Accent(Accent::Mark(Mark::Ddot)),
        "acute" => Structure::Accent(Accent::Mark(Mark::Acute)),
        "grave" => Structure::Accent(Accent::Mark(Mark::Grave)),
        "check" => Structure::Accent(Accent::Mark(Mark::Check)),
        _ => return None,
    };
    Some(hit)
}

fn big_op(name: &str) -> Option<BigOp> {
    let hit = match name {
        "sum" => BigOp::Sum,
        "prod" => BigOp::Prod,
        "coprod" => BigOp::Coprod,
        "union" | "bigcup" => BigOp::Union,
        "inter" | "bigcap" => BigOp::Inter,
        "int" => BigOp::Int,
        "dint" => BigOp::Dint,
        "tint" => BigOp::Tint,
        "oint" => BigOp::Oint,
        "lim" => BigOp::Lim,
        _ => return None,
    };
    Some(hit)
}

const MAX_KEYWORD: usize = 10;

fn lowercase<'b>(word: &str, buffer: &'b mut [u8; MAX_KEYWORD]) -> Option<&'b str> {
    let slot = buffer.get_mut(..word.len())?;
    slot.copy_from_slice(word.as_bytes());
    slot.make_ascii_lowercase();
    std::str::from_utf8(slot).ok()
}

fn keyword(word: &str) -> Option<Key> {
    let first = word.chars().next()?;
    let mut buffer = [0; MAX_KEYWORD];
    let lower = lowercase(word, &mut buffer)?;
    let upper = first.is_uppercase();
    if let Some(greek) = greek_named(lower) {
        return Some(Key::Greek(greek, upper));
    }
    if word.len() <= 2 && word != lower {
        return None;
    }
    if let Some((plain, double)) = arrow(lower) {
        return Some(Key::Symbol(if upper { double } else { plain }));
    }
    style_word(lower)
        .map(Key::Style)
        .or_else(|| structure(lower).map(Key::Structure))
        .or_else(|| symbol_named(lower).map(Key::Symbol))
        .or_else(|| function_named(lower).map(Key::Function))
        .or_else(|| big_op(lower).map(Key::BigOp))
}

fn is_style(key: &Key) -> bool {
    matches!(key, Key::Style(_))
}

fn split_word(word: &str) -> impl Iterator<Item = &str> {
    let mut rest = word;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let length = if keyword(rest).is_some() {
            rest.len()
        } else if let Some(prefix) = ["bold", "rm", "it"]
            .into_iter()
            .find(|prefix| rest.starts_with(prefix) && rest.len() > prefix.len())
        {
            prefix.len()
        } else {
            (4..=rest.len().saturating_sub(1).min(MAX_KEYWORD))
                .rev()
                .find(|&length| keyword(&rest[..length]).is_some_and(|key| !is_style(&key)))
                .unwrap_or(rest.len())
        };
        let (part, tail) = rest.split_at(length);
        rest = tail;
        Some(part)
    })
}

fn is_math_symbol(character: char) -> bool {
    matches!(
        character,
        '\u{0370}'..='\u{03FF}' | '\u{2190}'..='\u{22FF}' | '\u{2032}'..='\u{2034}' | '·'
    ) || SYMBOLS.iter().any(|(_, glyph)| *glyph == character)
}

pub(super) fn tokenize(script: &str) -> Vec<Token<'_>> {
    let mut out = Vec::new();
    let mut rest = script;
    while let Some(character) = rest.chars().next() {
        let mut length = character.len_utf8();
        match character {
            _ if character.is_whitespace() => {}
            '~' => out.push(Token::Space(0.5)),
            '`' => out.push(Token::Space(0.125)),
            '{' => out.push(Token::Open),
            '}' => out.push(Token::Close),
            '^' => out.push(Token::Sup),
            '_' => out.push(Token::Sub),
            '&' => out.push(Token::Amp),
            '#' => out.push(Token::Row),
            '"' => {
                let body = &rest[length..];
                let end = body.find('"');
                out.push(Token::Quoted(&body[..end.unwrap_or(body.len())]));
                length += end.map_or(body.len(), |end| end + 1);
            }
            _ if character.is_ascii_alphabetic() => {
                length = rest
                    .find(|next: char| !next.is_ascii_alphabetic())
                    .unwrap_or(rest.len());
                out.extend(split_word(&rest[..length]).map(Token::Word));
            }
            _ if character.is_ascii_digit() => {
                let bytes = rest.as_bytes();
                while let Some(&byte) = bytes.get(length)
                    && (byte.is_ascii_digit()
                        || (byte == b'.' && bytes.get(length + 1).is_some_and(u8::is_ascii_digit)))
                {
                    length += 1;
                }
                out.push(Token::Number(&rest[..length]));
            }
            _ if character.is_ascii() || is_math_symbol(character) => {
                out.push(Token::Sym(character));
            }
            _ => {
                length = rest
                    .find(|next: char| {
                        next.is_ascii() || is_math_symbol(next) || next.is_whitespace()
                    })
                    .unwrap_or(rest.len());
                out.push(Token::Text(&rest[..length]));
            }
        }
        rest = &rest[length..];
    }
    out
}

#[derive(Clone, Copy)]
pub(super) struct Glyphs {
    pua: bool,
}

impl Glyphs {
    pub(super) fn new(pua: bool) -> Self {
        Self { pua }
    }
}

fn scalar(value: u32) -> String {
    char::from_u32(value).map(String::from).unwrap_or_default()
}

fn push_scalar(out: &mut String, value: u32) {
    out.extend(char::from_u32(value));
}

fn ascii_pua(character: char) -> Option<u32> {
    let value = match character {
        '!' => 0xE03E,
        '@' => 0xE03F,
        '#' => 0xE040,
        '$' => 0xE041,
        '%' => 0xE042,
        '*' => 0xE043,
        '(' => 0xE044,
        ')' => 0xE045,
        '-' | '−' => 0xE046,
        '=' => 0xE047,
        '+' => 0xE048,
        '[' => 0xE049,
        ']' => 0xE04A,
        '{' => 0xE04B,
        '}' => 0xE04C,
        '|' => 0xE04D,
        ';' => 0xE04E,
        ':' => 0xE04F,
        '′' => 0xE050,
        '″' => 0xE051,
        ',' => 0xE052,
        '.' => 0xE053,
        '/' => 0xE054,
        '<' => 0xE055,
        '>' => 0xE056,
        '?' => 0xE057,
        _ => return None,
    };
    Some(value)
}

impl Glyphs {
    pub(super) fn letters(&self, word: &str, roman: bool) -> (String, Face) {
        if roman {
            return (word.to_string(), Face::math());
        }
        if !self.pua {
            return (word.to_string(), Face::italic());
        }
        let mut out = String::new();
        for character in word.chars() {
            let value = character as u32;
            if (97..=122).contains(&value) {
                push_scalar(&mut out, 0xE0E5 + value - 97);
            } else if (65..=90).contains(&value) {
                push_scalar(&mut out, 0xE000 + value - 65);
            } else {
                out.push(character);
            }
        }
        (out, Face::math())
    }

    pub(super) fn digits(&self, number: &str) -> String {
        if !self.pua {
            return number.to_string();
        }
        let mut out = String::new();
        for character in number.chars() {
            match character {
                '0' => push_scalar(&mut out, 0xE03D),
                '1'..='9' => push_scalar(&mut out, 0xE034 + character as u32 - 49),
                '.' => push_scalar(&mut out, 0xE053),
                other => out.push(other),
            }
        }
        out
    }

    pub(super) fn symbol(&self, character: char) -> (String, Face) {
        let character = match character {
            '-' => '−',
            '\'' => '′',
            other => other,
        };
        if self.pua
            && let Some(value) = ascii_pua(character)
        {
            return (scalar(value), Face::math());
        }
        if !self.pua && character.is_alphabetic() && (0x03B1..=0x03C9).contains(&(character as u32))
        {
            return (character.to_string(), Face::italic());
        }
        (character.to_string(), Face::math())
    }

    fn greek(&self, greek: Greek, upper: bool) -> (String, Face) {
        match greek {
            Greek::Letter(lower, capital, offset) => {
                if self.pua {
                    let base = if upper { 0xE085 } else { 0xE09D };
                    (scalar(base + offset), Face::math())
                } else if upper {
                    (capital.to_string(), Face::math())
                } else {
                    (lower.to_string(), Face::italic())
                }
            }
            Greek::Variant(glyph, code) => {
                if self.pua {
                    (scalar(code), Face::math())
                } else {
                    (glyph.to_string(), Face::italic())
                }
            }
        }
    }

    pub(super) fn delimiter(&self, delimiter: char) -> (String, Face) {
        if self.pua && delimiter == '|' {
            return (scalar(0xE101), Face::math());
        }
        self.symbol(delimiter)
    }

    pub(super) fn radical(&self) -> String {
        if self.pua {
            scalar(0xE05C)
        } else {
            "√".to_string()
        }
    }

    pub(super) fn bigop(&self, operator: BigOp) -> Option<(String, f32, bool)> {
        let (plain, pua, scale, limits) = match operator {
            BigOp::Sum => ('∑', Some(0xE067), 1.8, true),
            BigOp::Prod => ('∏', Some(0xE068), 1.8, true),
            BigOp::Coprod => ('∐', Some(0xE069), 1.8, true),
            BigOp::Union => ('⋃', None, 1.8, true),
            BigOp::Inter => ('⋂', None, 1.8, true),
            BigOp::Int => ('∫', Some(0xE05B), 2.0, false),
            BigOp::Dint => ('∬', None, 2.0, false),
            BigOp::Tint => ('∭', None, 2.0, false),
            BigOp::Oint => ('∮', None, 2.0, false),
            BigOp::Lim => return None,
        };
        let glyph = match pua {
            Some(value) if self.pua => scalar(value),
            Some(_) | None => plain.to_string(),
        };
        Some((glyph, scale, limits))
    }

    pub(super) fn accent(&self, mark: Mark) -> String {
        let (value, plain) = match mark {
            Mark::Hat => (0xE063, 'ˆ'),
            Mark::Tilde => (0xE066, '˜'),
            Mark::Dot => (0xE05F, '˙'),
            Mark::Ddot => (0xE060, '¨'),
            Mark::Acute => (0xE05D, '´'),
            Mark::Grave => (0xE05E, '`'),
            Mark::Check => (0xE064, 'ˇ'),
        };
        if self.pua {
            scalar(value)
        } else {
            plain.to_string()
        }
    }

    fn symbol_atom(&self, character: char) -> Node {
        let (text, face) = self.symbol(character);
        Node::Atom(text, face, char_class(character))
    }
}

#[derive(Clone)]
pub(super) enum Node {
    Atom(String, Face, Cls),
    Space(f32),
    Group(Vec<Node>),
    Script(Box<Node>, Option<Box<Node>>, Option<Box<Node>>),
    Frac(Box<Node>, Box<Node>, bool),
    Root(Box<Node>, Option<Box<Node>>),
    Fence(Option<char>, Box<Node>, Option<char>),
    Grid(GridKind, Vec<Vec<Node>>),
    BigOp(BigOp, Option<Box<Node>>, Option<Box<Node>>),
    Accent(Accent, Box<Node>),
    Amp,
    RowSep,
}

#[derive(Clone, Copy, Default)]
struct Style {
    roman: bool,
    bold: bool,
}

impl Style {
    fn apply(&mut self, command: StyleWord) {
        match command {
            StyleWord::Roman => self.roman = true,
            StyleWord::Italic => self.roman = false,
            StyleWord::Bold => self.bold = true,
        }
    }

    pub(super) fn letters(&self, face: Face) -> Face {
        face.with_bold(self.bold)
    }
}

pub(super) const MAX_DEPTH: usize = 64;

pub(super) fn depth(nodes: &[Node]) -> usize {
    let mut deepest = 0;
    let mut pending: Vec<(&Node, usize)> = nodes.iter().map(|node| (node, 1)).collect();
    while let Some((node, level)) = pending.pop() {
        deepest = deepest.max(level);
        let next = level + 1;
        match node {
            Node::Atom(..) | Node::Space(_) | Node::Amp | Node::RowSep => {}
            Node::Group(list) => pending.extend(list.iter().map(|child| (child, next))),
            Node::Script(base, sub, sup) => {
                pending.push((base, next));
                pending.extend(sub.iter().chain(sup).map(|child| (&**child, next)));
            }
            Node::BigOp(_, sub, sup) => {
                pending.extend(sub.iter().chain(sup).map(|child| (&**child, next)));
            }
            Node::Frac(numerator, denominator, _) => {
                pending.push((numerator, next));
                pending.push((denominator, next));
            }
            Node::Root(content, index) => {
                pending.push((content, next));
                pending.extend(index.iter().map(|child| (&**child, next)));
            }
            Node::Fence(_, inner, _) | Node::Accent(_, inner) => pending.push((inner, next)),
            Node::Grid(_, rows) => pending.extend(rows.iter().flatten().map(|cell| (cell, next))),
        }
    }
    deepest
}

#[derive(Clone, Copy, PartialEq)]
enum Terminator {
    Close,
    Right,
}

fn terminator(token: &Token<'_>) -> Option<Terminator> {
    match token {
        Token::Close => Some(Terminator::Close),
        Token::Word(word) if keyword(word) == Some(Key::Structure(Structure::Right)) => {
            Some(Terminator::Right)
        }
        _ => None,
    }
}

fn script_side(token: &Token<'_>) -> Option<Side> {
    match token {
        Token::Sub => Some(Side::Sub),
        Token::Sup => Some(Side::Sup),
        Token::Word(word) => match keyword(word) {
            Some(Key::Structure(Structure::Script(side))) => Some(side),
            _ => None,
        },
        _ => None,
    }
}

fn attach(base: Node, sub: Option<Node>, sup: Option<Node>) -> Node {
    if sub.is_none() && sup.is_none() {
        return base;
    }
    let (sub, sup) = (sub.map(Box::new), sup.map(Box::new));
    match base {
        Node::BigOp(operator, None, None) => Node::BigOp(operator, sub, sup),
        base => Node::Script(Box::new(base), sub, sup),
    }
}

fn fence_named(word: &str) -> Option<char> {
    let mut buffer = [0; MAX_KEYWORD];
    lowercase(word, &mut buffer)
        .and_then(symbol_named)
        .filter(|&glyph| {
            matches!(glyph, '|' | '‖') || matches!(char_class(glyph), Cls::Open | Cls::Close)
        })
}

pub(super) struct Parser<'a> {
    tokens: Vec<Token<'a>>,
    at: usize,
    glyphs: Glyphs,
    nesting: usize,
    too_deep: bool,
}

impl<'a> Parser<'a> {
    pub(super) fn new(tokens: Vec<Token<'a>>, glyphs: Glyphs) -> Self {
        Self {
            tokens,
            at: 0,
            glyphs,
            nesting: 0,
            too_deep: false,
        }
    }

    fn peek(&self) -> Option<&Token<'a>> {
        self.tokens.get(self.at)
    }

    fn give_up(&mut self) {
        self.too_deep = true;
        self.at = self.tokens.len();
    }

    fn terminator_here(&self) -> Option<Terminator> {
        self.tokens.get(self.at).and_then(terminator)
    }

    pub(super) fn parse_all(&mut self) -> Option<Vec<Node>> {
        let mut out = Vec::new();
        while self.at < self.tokens.len() {
            out.extend(self.list(Style::default()));
            match self.terminator_here() {
                Some(Terminator::Close) => self.at += 1,
                Some(Terminator::Right) => {
                    self.at += 1;
                    _ = self.delimiter();
                }
                None => {}
            }
        }
        (!self.too_deep && depth(&out) <= MAX_DEPTH).then_some(out)
    }

    fn list(&mut self, style: Style) -> Vec<Node> {
        let mut current = style;
        let mut out = Vec::new();
        while let Some(&token) = self.peek() {
            if terminator(&token).is_some() {
                break;
            }
            match &token {
                Token::Amp => {
                    self.at += 1;
                    out.push(Node::Amp);
                    continue;
                }
                Token::Row => {
                    self.at += 1;
                    out.push(Node::RowSep);
                    continue;
                }
                Token::Word(word) => {
                    let key = keyword(word);
                    if let Some(Key::Structure(Structure::Fraction(bar))) = key {
                        self.at += 1;
                        let numerator = out
                            .pop_if(|node| !matches!(node, Node::Amp | Node::RowSep))
                            .unwrap_or(Node::Group(Vec::new()));
                        if depth(std::slice::from_ref(&numerator)) >= MAX_DEPTH {
                            self.give_up();
                            return out;
                        }
                        let denominator =
                            self.item(&mut current).unwrap_or(Node::Group(Vec::new()));
                        out.push(Node::Frac(Box::new(numerator), Box::new(denominator), bar));
                        continue;
                    }
                    if let Some(Key::Style(command)) = key {
                        self.at += 1;
                        current.apply(command);
                        continue;
                    }
                }
                _ => {}
            }
            if let Some(node) = self.item(&mut current) {
                out.push(node);
            }
        }
        out
    }

    fn item(&mut self, style: &mut Style) -> Option<Node> {
        let mut base = match self.operand(style) {
            Some(node) => node,
            None if matches!(self.peek(), Some(Token::Sub | Token::Sup)) => Node::Group(Vec::new()),
            None => return None,
        };
        let mut sub: Option<Node> = None;
        let mut sup: Option<Node> = None;
        while let Some(side) = self.peek().and_then(script_side) {
            self.at += 1;
            let repeated = match side {
                Side::Sub => sub.is_some(),
                Side::Sup => sup.is_some(),
            };
            if repeated {
                base = attach(base, sub.take(), sup.take());
                if depth(std::slice::from_ref(&base)) >= MAX_DEPTH {
                    self.give_up();
                    return Some(base);
                }
            }
            let argument = Some(self.argument(*style));
            match side {
                Side::Sub => sub = argument,
                Side::Sup => sup = argument,
            }
        }
        Some(attach(base, sub, sup))
    }

    fn argument(&mut self, style: Style) -> Node {
        let mut current = style;
        self.operand(&mut current)
            .unwrap_or(Node::Group(Vec::new()))
    }

    fn operand(&mut self, style: &mut Style) -> Option<Node> {
        while let Some(Token::Word(word)) = self.peek()
            && let Some(Key::Style(command)) = keyword(word)
        {
            self.at += 1;
            style.apply(command);
        }
        self.primary(*style)
    }

    fn primary(&mut self, style: Style) -> Option<Node> {
        if self.nesting >= MAX_DEPTH {
            self.give_up();
            return None;
        }
        self.nesting += 1;
        let node = self.primary_here(style);
        self.nesting -= 1;
        node
    }

    fn primary_here(&mut self, style: Style) -> Option<Node> {
        let token = *self.peek()?;
        if terminator(&token).is_some() {
            return None;
        }
        self.at += 1;
        match token {
            Token::Open => {
                let inner = self.list(style);
                if self.terminator_here() == Some(Terminator::Close) {
                    self.at += 1;
                }
                Some(Node::Group(inner))
            }
            Token::Close | Token::Amp | Token::Row | Token::Sup | Token::Sub => {
                self.at -= 1;
                None
            }
            Token::Space(amount) => Some(Node::Space(amount)),
            Token::Number(number) => Some(Node::Atom(
                self.glyphs.digits(number),
                style.letters(Face::math()),
                Cls::Ord,
            )),
            Token::Sym(character) => Some(self.glyphs.symbol_atom(character)),
            Token::Text(text) => Some(Node::Atom(
                text.to_string(),
                style.letters(Face::text()),
                Cls::Ord,
            )),
            Token::Quoted(text) => Some(self.quoted(text, style)),
            Token::Word(word) => Some(self.word(word, style)),
        }
    }

    fn word(&mut self, word: &str, style: Style) -> Node {
        let Some(key) = keyword(word) else {
            let (text, face) = self.glyphs.letters(word, style.roman);
            return Node::Atom(text, style.letters(face), Cls::Ord);
        };
        match key {
            Key::Style(_) => Node::Group(Vec::new()),
            Key::Structure(structure) => self.structure(structure, style),
            Key::Symbol(character) => self.glyphs.symbol_atom(character),
            Key::Greek(greek, upper) => {
                let (text, face) = self.glyphs.greek(greek, upper);
                let face = if style.roman && !self.glyphs.pua {
                    Face::math()
                } else {
                    face
                };
                Node::Atom(text, style.letters(face), Cls::Ord)
            }
            Key::Function(name) => {
                Node::Atom(name.to_string(), style.letters(Face::math()), Cls::Ord)
            }
            Key::BigOp(operator) => Node::BigOp(operator, None, None),
        }
    }

    fn structure(&mut self, found: Structure, style: Style) -> Node {
        match found {
            Structure::Root => {
                let index = self.argument(style);
                if let Some(Token::Word(next)) = self.peek()
                    && next.eq_ignore_ascii_case("of")
                {
                    self.at += 1;
                    return Node::Root(Box::new(self.argument(style)), Some(Box::new(index)));
                }
                Node::Root(Box::new(index), None)
            }
            Structure::Left => {
                let left = self.delimiter();
                let inner = self.list(style);
                let mut right = None;
                if self.terminator_here() == Some(Terminator::Right) {
                    self.at += 1;
                    right = self.delimiter();
                }
                Node::Fence(left, Box::new(Node::Group(inner)), right)
            }
            Structure::Grid(kind) => Node::Grid(kind, rows(self.argument(style))),
            Structure::Accent(accent) => Node::Accent(accent, Box::new(self.argument(style))),
            Structure::Fraction(_) | Structure::Of | Structure::Right | Structure::Script(_) => {
                Node::Group(Vec::new())
            }
        }
    }

    fn delimiter(&mut self) -> Option<char> {
        let delimiter = match *self.peek()? {
            Token::Open => '{',
            Token::Close => '}',
            Token::Sym(character) => character,
            Token::Word(word) => fence_named(word)?,
            Token::Number(_)
            | Token::Text(_)
            | Token::Quoted(_)
            | Token::Sup
            | Token::Sub
            | Token::Amp
            | Token::Row
            | Token::Space(_) => return None,
        };
        self.at += 1;
        (delimiter != '.').then_some(delimiter)
    }

    fn quoted(&self, text: &str, style: Style) -> Node {
        let mut parts = Vec::new();
        let mut rest = text;
        while let Some(first) = rest.chars().next() {
            let ascii = first.is_ascii();
            let end = rest
                .find(|next: char| next.is_ascii() != ascii)
                .unwrap_or(rest.len());
            let (part, tail) = rest.split_at(end);
            let face = if ascii { Face::math() } else { Face::text() };
            parts.push(Node::Atom(part.to_string(), style.letters(face), Cls::Ord));
            rest = tail;
        }
        Node::Group(parts)
    }
}

fn char_class(character: char) -> Cls {
    match character {
        '+' | '-' | '−' | '*' | '×' | '÷' | '±' | '∓' | '⋅' | '·' | '∘' | '∙' | '∩' | '∪' | '∧'
        | '∨' | '⊕' | '⊗' | '⊖' | '⊙' | '⊎' => Cls::Bin,
        '=' | '<' | '>' | '≤' | '≥' | '≠' | '≈' | '∼' | '≃' | '≡' | '≅' | '≐' | '≒' | '≪' | '≫'
        | '≺' | '≻' | '∈' | '∉' | '∋' | '⊂' | '⊃' | '⊆' | '⊇' | '∝' | '⊥' | '∥' | '↦' | '→'
        | '←' | '↔' | '↑' | '↓' | '↕' | '⇒' | '⇐' | '⇔' | '⇑' | '⇓' | '⇕' => {
            Cls::Rel
        }
        '(' | '[' | '⟨' | '⌈' | '⌊' => Cls::Open,
        ')' | ']' | '⟩' | '⌉' | '⌋' => Cls::Close,
        ',' | ';' => Cls::Punct,
        _ => Cls::Ord,
    }
}

fn rows(node: Node) -> Vec<Vec<Node>> {
    match node {
        Node::Group(list) => rows_of(&list),
        other => vec![vec![other]],
    }
}

pub(super) fn rows_of(list: &[Node]) -> Vec<Vec<Node>> {
    let mut out = Vec::new();
    let mut row = Vec::new();
    let mut cell = Vec::new();
    for node in list {
        match node {
            Node::Amp => {
                row.push(Node::Group(std::mem::take(&mut cell)));
            }
            Node::RowSep => {
                row.push(Node::Group(std::mem::take(&mut cell)));
                out.push(std::mem::take(&mut row));
            }
            other => cell.push(other.clone()),
        }
    }
    row.push(Node::Group(std::mem::take(&mut cell)));
    out.push(row);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_equation_words_do_not_recurse_or_scan_quadratically() {
        let plain = "q".repeat(100_000);
        assert_eq!(split_word(&plain).collect::<Vec<_>>(), [plain.as_str()]);
        let styles = "rm".repeat(20_000) + "alpha";
        let parts: Vec<&str> = split_word(&styles).collect();
        assert_eq!(parts.len(), 20_001);
        assert_eq!(parts.last().copied(), Some("alpha"));
    }

    #[test]
    fn keywords_split_like_the_script() {
        let alpha = Greek::Letter('α', 'Α', 0);
        assert_eq!(keyword("alpha"), Some(Key::Greek(alpha, false)));
        assert_eq!(keyword("Alpha"), Some(Key::Greek(alpha, true)));
        assert_eq!(keyword("rm"), Some(Key::Style(StyleWord::Roman)));
        assert_eq!(keyword("sqrt"), Some(Key::Structure(Structure::Root)));
        assert_eq!(keyword("sum"), Some(Key::BigOp(BigOp::Sum)));
        assert_eq!(keyword("Rarrow"), Some(Key::Symbol('⇒')));
    }

    #[test]
    fn words_split_before_keywords() {
        assert_eq!(split_word("sqrtx").collect::<Vec<_>>(), ["sqrt", "x"]);
        assert_eq!(split_word("bold").collect::<Vec<_>>(), ["bold"]);
        assert_eq!(split_word("rmalpha").collect::<Vec<_>>(), ["rm", "alpha"]);
        assert_eq!(split_word("abcdef").collect::<Vec<_>>(), ["abcdef"]);
        assert_eq!(
            split_word("rmboldit").collect::<Vec<_>>(),
            ["rm", "bold", "it"]
        );
        assert_eq!(split_word("sqrtrm").collect::<Vec<_>>(), ["sqrt", "rm"]);
        assert_eq!(split_word("SQRTx").collect::<Vec<_>>(), ["SQRT", "x"]);
        assert_eq!(
            split_word("rightarrowq").collect::<Vec<_>>(),
            ["rightarrow", "q"]
        );
        assert_eq!(
            split_word("varepsilonit").collect::<Vec<_>>(),
            ["varepsilon", "it"]
        );
        assert_eq!(
            split_word("alphasqrtx").collect::<Vec<_>>(),
            ["alpha", "sqrt", "x"]
        );
        assert_eq!(split_word("xrmalpha").collect::<Vec<_>>(), ["xrmalpha"]);
    }

    #[test]
    fn tokenize_keeps_structure() {
        let tokens = tokenize("a^2 + {b over c}");
        assert!(matches!(tokens[0], Token::Word("a")));
        assert!(matches!(tokens[1], Token::Sup));
        assert!(matches!(tokens[2], Token::Number("2")));
    }

    fn parse(script: &str) -> Option<Vec<Node>> {
        Parser::new(tokenize(script), Glyphs::new(false)).parse_all()
    }

    #[test]
    fn nesting_stops_at_the_depth_limit() {
        let inside = "{".repeat(MAX_DEPTH - 1) + "x";
        assert_eq!(depth(&parse(&inside).unwrap()), MAX_DEPTH);
        assert!(parse(&("{".repeat(MAX_DEPTH) + "x")).is_none());
        assert!(parse(&("x".to_string() + &" over y".repeat(MAX_DEPTH - 1))).is_some());
        assert!(parse(&("x".to_string() + &" over y".repeat(MAX_DEPTH))).is_none());
        assert!(parse(&"sqrt ".repeat(100_000)).is_none());
        assert!(parse(&("x".to_string() + &"^a".repeat(MAX_DEPTH - 1))).is_some());
        assert!(parse(&("x".to_string() + &"^a".repeat(MAX_DEPTH))).is_none());
        assert!(parse(&("x".to_string() + &"_a".repeat(1_000_000))).is_none());
    }

    fn shape(node: &Node) -> String {
        let optional = |node: &Option<Box<Node>>| node.as_deref().map(shape).unwrap_or_default();
        match node {
            Node::Atom(text, face, _) if face.kind == FaceKind::Math => format!("'{text}'"),
            Node::Atom(text, ..) => text.clone(),
            Node::Group(list) => format!("{{{}}}", shapes(list)),
            Node::Script(base, sub, sup) => {
                format!("S({},{},{})", shape(base), optional(sub), optional(sup))
            }
            Node::BigOp(operator, sub, sup) => {
                format!("{operator:?}({},{})", optional(sub), optional(sup))
            }
            Node::Frac(numerator, denominator, _) => {
                format!("F({},{})", shape(numerator), shape(denominator))
            }
            Node::Fence(left, inner, right) => {
                format!("[{left:?}{}{right:?}]", shape(inner))
            }
            Node::Space(_) => "~".into(),
            Node::Root(..) | Node::Grid(..) | Node::Accent(..) => "?".into(),
            Node::Amp => "&".into(),
            Node::RowSep => "#".into(),
        }
    }

    fn shapes(nodes: &[Node]) -> String {
        nodes.iter().map(shape).collect::<Vec<_>>().join(" ")
    }

    fn shaped(script: &str) -> String {
        shapes(&parse(script).unwrap())
    }

    #[test]
    fn stray_terminators_consume_only_themselves() {
        assert_eq!(shaped("x } = y"), "x '=' y");
        assert_eq!(shaped("x } } y"), "x y");
        assert_eq!(shaped("x right ) = y"), "x '=' y");
    }

    #[test]
    fn right_closes_its_fence_after_a_pending_operand() {
        for pending in ["^", "_", " over", " sqrt", " sub"] {
            let script = format!("left ( x{pending} right ) + y");
            let nodes = parse(&script).unwrap();
            assert!(
                matches!(nodes[0], Node::Fence(Some('('), _, Some(')'))),
                "{script}"
            );
            assert_eq!(shapes(&nodes[1..]), "'+' y", "{script}");
        }
    }

    #[test]
    fn style_words_never_become_operands() {
        assert_eq!(shaped("km over rm h"), "F(km,'h')");
        assert_eq!(shaped("km atop bold rm h"), "F(km,'h')");
        assert_eq!(shaped("x^rm y z"), "S(x,,'y') z");
        assert_eq!(shaped("a over rm b c"), "F(a,'b') 'c'");
        assert_eq!(shaped("a over rm ^2"), "F(a,S({},,'2'))");
    }

    #[test]
    fn separators_never_become_numerators() {
        for word in ["over", "atop"] {
            assert_eq!(shaped(&format!("a # {word} b")), "a # F({},b)");

            let nodes = parse(&format!("matrix{{a & {word} b # c & d}}")).unwrap();
            let [Node::Grid(GridKind::Matrix, grid)] = nodes.as_slice() else {
                panic!("{word}");
            };
            let cells: Vec<Vec<String>> = grid
                .iter()
                .map(|row| row.iter().map(shape).collect())
                .collect();
            assert_eq!(cells, [["{a}", "{F({},b)}"], ["{c}", "{d}"]], "{word}");
        }
    }

    #[test]
    fn repeated_scripts_keep_every_operand() {
        assert_eq!(shaped("x^a^b"), "S(S(x,,a),,b)");
        assert_eq!(shaped("x_i_j"), "S(S(x,i,),j,)");
        assert_eq!(shaped("x_i^k_j"), "S(S(x,i,k),j,)");
        assert_eq!(shaped("sum_a_b"), "S(Sum(a,),b,)");
        assert_eq!(shaped("sum from a to n"), "Sum(a,n)");
        assert_eq!(shaped("sum_a^n^m"), "S(Sum(a,n),,m)");
        assert_eq!(shaped("{sum_a}_b"), "S({Sum(a,)},b,)");
    }

    #[test]
    fn delimiters_come_from_the_symbol_table() {
        assert_eq!(
            shaped("left LFLOOR x right rfloor"),
            "[Some('⌊'){x}Some('⌋')]"
        );
        assert_eq!(shaped("left dvert x right vert"), "[Some('‖'){x}Some('|')]");
        assert_eq!(shaped("left ⌈ x right ."), "[Some('⌈'){x}None]");
        assert_eq!(shaped("left x right times"), "[None{x}None] '×'");
    }

    #[test]
    fn rows_split_on_cells_and_lines() {
        let list = vec![
            Node::Atom("a".into(), Face::math(), Cls::Ord),
            Node::Amp,
            Node::Atom("b".into(), Face::math(), Cls::Ord),
            Node::RowSep,
            Node::Atom("c".into(), Face::math(), Cls::Ord),
        ];
        let grid = rows_of(&list);
        assert_eq!(grid.len(), 2);
        assert_eq!(grid[0].len(), 2);
        assert_eq!(grid[1].len(), 1);
    }
}
