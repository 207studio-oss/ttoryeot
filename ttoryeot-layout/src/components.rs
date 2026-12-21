use crate::scene::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Page,
    Body,
    Header,
    Footer,
    MasterPage,
    PageNumber,
    Footnote,
    Paragraph,
    Table,
    Cell,
    Picture,
    Shape,
    Equation,
    Caption,
    Control,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Page => "쪽",
            Kind::Body => "본문",
            Kind::Header => "머리말",
            Kind::Footer => "꼬리말",
            Kind::MasterPage => "바탕쪽",
            Kind::PageNumber => "쪽 번호",
            Kind::Footnote => "각주",
            Kind::Paragraph => "문단",
            Kind::Table => "표",
            Kind::Cell => "칸",
            Kind::Picture => "그림",
            Kind::Shape => "도형",
            Kind::Equation => "수식",
            Kind::Caption => "캡션",
            Kind::Control => "컨트롤",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Kind::Page => "page",
            Kind::Body => "body",
            Kind::Header => "header",
            Kind::Footer => "footer",
            Kind::MasterPage => "master-page",
            Kind::PageNumber => "page-number",
            Kind::Footnote => "footnote",
            Kind::Paragraph => "paragraph",
            Kind::Table => "table",
            Kind::Cell => "cell",
            Kind::Picture => "picture",
            Kind::Shape => "shape",
            Kind::Equation => "equation",
            Kind::Caption => "caption",
            Kind::Control => "control",
        }
    }

    pub fn is_object(self) -> bool {
        matches!(
            self,
            Kind::Table | Kind::Picture | Kind::Shape | Kind::Equation
        )
    }

    pub fn is_frame(self) -> bool {
        matches!(self, Kind::Page | Kind::Body | Kind::Control)
    }
}

#[derive(Clone, Debug)]
pub struct Component {
    pub id: usize,
    pub parent: Option<usize>,
    pub depth: usize,
    pub kind: Kind,
    pub name: String,
    pub text: String,
    pub content: String,
    pub origin: Option<hwp_model::ParagraphOrigin>,
    pub bounds: Rect,
    pub ink: bool,
    pub floating: bool,
    pub behind: bool,
    pub hidden: bool,
    pub chars: Vec<CharBox>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CharBox {
    pub index: u32,
    pub rect: Rect,
}

impl Component {
    pub fn unseen(&self) -> bool {
        self.kind.is_frame() || self.hidden || !self.ink || self.behind
    }

    pub fn contains(&self, x: f32, y: f32, slop: f32) -> bool {
        let b = self.bounds;
        x >= b.x - slop && x <= b.right() + slop && y >= b.y - slop && y <= b.bottom() + slop
    }

    pub fn intersects(&self, rect: Rect) -> bool {
        let b = self.bounds;
        b.x <= rect.right() && rect.x <= b.right() && b.y <= rect.bottom() && rect.y <= b.bottom()
    }
}

#[derive(Clone, Debug, Default)]
pub struct PageComponents {
    pub width: f32,
    pub height: f32,
    pub components: Vec<Component>,
}

impl PageComponents {
    pub fn get(&self, id: usize) -> Option<&Component> {
        self.components.get(id)
    }

    pub fn at(&self, x: f32, y: f32, slop: f32) -> Option<&Component> {
        self.components
            .iter()
            .filter(|component| component.contains(x, y, slop))
            .min_by(|a, b| {
                let area = |c: &Component| c.bounds.width * c.bounds.height;
                (a.behind, area(a))
                    .partial_cmp(&(b.behind, area(b)))
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(b.id.cmp(&a.id))
            })
    }

    pub fn in_rect(&self, rect: Rect) -> Vec<&Component> {
        self.components
            .iter()
            .filter(|component| component.intersects(rect))
            .collect()
    }

    pub fn path(&self, id: usize) -> String {
        let mut names = Vec::new();
        let mut child: Option<Kind> = None;
        let mut next = self.get(id);
        while let Some(component) = next {
            let plumbing = matches!(component.kind, Kind::Page | Kind::Body);
            let anchor = component.kind == Kind::Paragraph && child.is_some_and(Kind::is_object);
            if component.id == id || !(plumbing || anchor) {
                names.push(component.name.as_str());
                child = Some(component.kind);
            }
            next = component.parent.and_then(|parent| self.get(parent));
        }
        names.reverse();
        names.join(" > ")
    }
}
