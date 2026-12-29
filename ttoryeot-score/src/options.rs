use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

const DROP_KINDS: [&str; 4] = ["glyphs", "fill", "stroke", "image"];

#[derive(Debug)]
pub enum Command {
    Opens(Opens),
    NeedRefs(NeedRefs),
    Score(Score),
    TextBaseline(TextBaseline),
    Bench(Bench),
}

#[derive(Debug)]
pub struct Opens {
    pub documents: PathBuf,
    pub out: PathBuf,
    pub password: Option<String>,
}

#[derive(Debug)]
pub struct NeedRefs {
    pub documents: PathBuf,
    pub manifest: String,
    pub root: PathBuf,
    pub out: PathBuf,
    pub scores: Option<PathBuf>,
}

#[derive(Debug)]
pub struct Score {
    pub documents: PathBuf,
    pub manifest: String,
    pub candidate: Source,
    pub out: PathBuf,
    pub password: Option<String>,
    pub detail: Detail,
    pub dump_structure: Option<PathBuf>,
}

#[derive(Debug)]
pub enum Source {
    Reference,
    Blank,
    Ttoryeot {
        fonts: String,
        source_fonts: Option<SourceFonts>,
        drop: BTreeSet<&'static str>,
    },
}

impl Source {
    pub fn name(&self) -> &'static str {
        match self {
            Source::Reference => "self",
            Source::Blank => "blank",
            Source::Ttoryeot { .. } => "ttoryeot",
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct SourceFonts {
    pub source: String,
    pub paths: String,
}

#[derive(Debug)]
pub enum Detail {
    All,
    Listed(BTreeSet<usize>),
}

impl Detail {
    pub fn includes(&self, index: usize) -> bool {
        match self {
            Detail::All => true,
            Detail::Listed(indexes) => indexes.contains(&index),
        }
    }
}

#[derive(Debug)]
pub struct TextBaseline {
    pub documents: PathBuf,
    pub manifest: String,
    pub out: PathBuf,
    pub password: Option<String>,
}

#[derive(Debug)]
pub struct Bench {
    pub document: PathBuf,
    pub fonts: String,
    pub runs: usize,
    pub warmup: usize,
    pub password: Option<String>,
}

impl Command {
    pub fn parse(mut args: impl Iterator<Item = String>) -> Result<Self, String> {
        let name = args.next().ok_or("no command")?;
        let mut flags = Flags::parse(args)?;
        let command = match name.as_str() {
            "opens" => Command::Opens(Opens {
                documents: flags.path("documents")?,
                out: flags.path("out")?,
                password: flags.password()?,
            }),
            "need-refs" => Command::NeedRefs(NeedRefs {
                documents: flags.path("documents")?,
                manifest: flags.text("manifest")?,
                root: flags.path("root")?,
                out: flags.path("out")?,
                scores: flags.take("scores").map(PathBuf::from),
            }),
            "score" => Command::Score(Score {
                documents: flags.path("documents")?,
                manifest: flags.text("manifest")?,
                candidate: flags.source()?,
                out: flags.path("out")?,
                password: flags.password()?,
                detail: flags.detail()?,
                dump_structure: flags.take("dump-structure").map(PathBuf::from),
            }),
            "text-baseline" => Command::TextBaseline(TextBaseline {
                documents: flags.path("documents")?,
                manifest: flags.text("manifest")?,
                out: flags.path("out")?,
                password: flags.password()?,
            }),
            "bench" => Command::Bench(Bench {
                document: flags.path("document")?,
                fonts: flags.text("fonts")?,
                runs: flags.number("runs")?.unwrap_or(20),
                warmup: flags.number("warmup")?.unwrap_or(3),
                password: flags.password()?,
            }),
            other => return Err(format!("unknown command {other}")),
        };
        match flags.0.keys().next() {
            Some(unknown) => Err(format!("unknown flag --{unknown} for {name}")),
            None => Ok(command),
        }
    }
}

struct Flags(BTreeMap<String, String>);

impl Flags {
    fn parse(mut args: impl Iterator<Item = String>) -> Result<Self, String> {
        let mut values = BTreeMap::new();
        while let Some(flag) = args.next() {
            let name = flag
                .strip_prefix("--")
                .ok_or(format!("expected --flag, got {flag}"))?;
            let value = args.next().ok_or(format!("--{name} needs a value"))?;
            if values.insert(name.to_string(), value).is_some() {
                return Err(format!("--{name} given twice"));
            }
        }
        Ok(Self(values))
    }

    fn take(&mut self, name: &str) -> Option<String> {
        self.0.remove(name)
    }

    fn text(&mut self, name: &str) -> Result<String, String> {
        self.take(name).ok_or(format!("--{name} is required"))
    }

    fn path(&mut self, name: &str) -> Result<PathBuf, String> {
        self.text(name).map(PathBuf::from)
    }

    fn number(&mut self, name: &str) -> Result<Option<usize>, String> {
        self.take(name)
            .map(|value| {
                value
                    .parse()
                    .map_err(|_| format!("--{name} needs a number"))
            })
            .transpose()
    }

    fn password(&mut self) -> Result<Option<String>, String> {
        self.take("password-env")
            .map(|variable| {
                std::env::var(&variable)
                    .map_err(|_| format!("environment variable {variable} is not set"))
            })
            .transpose()
    }

    fn source(&mut self) -> Result<Source, String> {
        match self.text("candidate")?.as_str() {
            "self" => Ok(Source::Reference),
            "blank" => Ok(Source::Blank),
            "ttoryeot" => Ok(Source::Ttoryeot {
                fonts: self.text("fonts")?,
                source_fonts: self
                    .take("source-fonts")
                    .map(|spec| {
                        spec.split_once('=')
                            .map(|(source, paths)| SourceFonts {
                                source: source.to_string(),
                                paths: paths.to_string(),
                            })
                            .ok_or("--source-fonts needs <source text>=<paths>")
                    })
                    .transpose()?,
                drop: match self.take("drop") {
                    None => BTreeSet::new(),
                    Some(list) => list
                        .split(',')
                        .map(|name| {
                            DROP_KINDS
                                .into_iter()
                                .find(|kind| *kind == name)
                                .ok_or(format!("unknown --drop kind {name:?}"))
                        })
                        .collect::<Result<_, _>>()?,
                },
            }),
            other => Err(format!("unknown candidate {other}")),
        }
    }

    fn detail(&mut self) -> Result<Detail, String> {
        Ok(match self.take("detail").as_deref() {
            None => Detail::Listed(BTreeSet::new()),
            Some("all") => Detail::All,
            Some(list) => Detail::Listed(
                list.split(',')
                    .map(|index| index.parse().map_err(|_| "--detail needs numbers or all"))
                    .collect::<Result<_, _>>()?,
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> Result<Command, String> {
        Command::parse(line.split(' ').map(str::to_string))
    }

    const SCORE: &str = "score --documents d --manifest m --candidate ttoryeot --fonts f --out o";

    #[test]
    fn drop_takes_only_the_four_drawable_kinds() {
        let Ok(Command::Score(score)) = parse(&format!("{SCORE} --drop glyphs,image")) else {
            panic!("score");
        };
        let Source::Ttoryeot { drop, .. } = score.candidate else {
            panic!("candidate");
        };
        assert_eq!(drop.into_iter().collect::<Vec<_>>(), ["glyphs", "image"]);
        for bad in ["glyph", "state", "fill,"] {
            let error = parse(&format!("{SCORE} --drop {bad}")).unwrap_err();
            assert!(error.contains("--drop kind"), "{bad}: {error}");
        }
    }

    #[test]
    fn unknown_and_duplicate_flags_are_errors() {
        assert_eq!(
            parse(&format!("{SCORE} --detial all")).unwrap_err(),
            "unknown flag --detial for score"
        );
        assert_eq!(
            parse(&format!("{SCORE} --out p")).unwrap_err(),
            "--out given twice"
        );
        assert_eq!(
            parse("score --documents d --manifest m --candidate blank --out o --drop fill")
                .unwrap_err(),
            "unknown flag --drop for score"
        );
        assert_eq!(
            parse("opens --documents d --out o --manifest m").unwrap_err(),
            "unknown flag --manifest for opens"
        );
    }
}
