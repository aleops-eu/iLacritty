//! Split pane layout.

use serde::{Deserialize, Serialize};

pub type PaneId = u64;

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaneDirection {
    Left,
    Right,
    Up,
    Down,
}

impl PaneDirection {
    fn axis(self) -> SplitAxis {
        match self {
            Self::Left | Self::Right => SplitAxis::Horizontal,
            Self::Up | Self::Down => SplitAxis::Vertical,
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum PaneAction {
    Split(PaneDirection),
    FocusNext,
    FocusPrevious,
    Focus(PaneDirection),
    Resize(PaneDirection),
    Equalize,
    ToggleZoom,
    NewTab,
    NextTab,
    PreviousTab,
    SelectTab(usize),
    LastTab,
    CloseTab(usize),
    MoveTabLeft,
    MoveTabRight,
    CloseCurrentTab,
    ClosePane,
}

pub struct TabBarGeometry {
    pub tabs: Vec<PaneRect>,
    pub new_tab: PaneRect,
}

impl TabBarGeometry {
    pub fn new(width: f32, height: f32, left: f32, count: usize, cell_width: f32) -> Self {
        let button = (cell_width * 3.).round();
        let available = (width - left - button).max(0.);
        let count = count.max(1);
        let tab_width = (available / count as f32).floor();

        let tabs = (0..count)
            .map(|index| PaneRect::new(left + index as f32 * tab_width, 0., tab_width, height))
            .collect();
        let new_tab = PaneRect::new(left + tab_width * count as f32, 0., button, height);

        Self { tabs, new_tab }
    }

    pub fn close_button(&self, index: usize, cell_width: f32) -> Option<PaneRect> {
        let tab = self.tabs.get(index)?;
        let size = (cell_width * 3.).round();
        (tab.width > size * 2.)
            .then(|| PaneRect::new(tab.x + tab.width - size, tab.y, size, tab.height))
    }

    pub fn tab_index_at(&self, x: f32) -> Option<usize> {
        let last = self.tabs.len().checked_sub(1)?;
        Some(
            self.tabs
                .iter()
                .position(|tab| x < tab.x + tab.width)
                .unwrap_or(last),
        )
    }

    pub fn hit(&self, x: f32, y: f32, cell_width: f32) -> Option<TabBarHover> {
        if self.new_tab.contains(x, y) {
            return Some(TabBarHover::NewTab);
        }

        let index = self.tabs.iter().position(|rect| rect.contains(x, y))?;
        match self.close_button(index, cell_width) {
            Some(close) if close.contains(x, y) => Some(TabBarHover::Close(index)),
            _ => Some(TabBarHover::Tab(index)),
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum TabBarHover {
    Tab(usize),
    Close(usize),
    NewTab,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum SplitAxis {
    Horizontal,
    Vertical,
}

#[derive(Debug, Copy, Clone, PartialEq, Default)]
pub struct PaneRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl PaneRect {
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self { x, y, width, height }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }

    fn right(&self) -> f32 {
        self.x + self.width
    }

    fn bottom(&self) -> f32 {
        self.y + self.height
    }
}

#[derive(Debug, Clone)]
pub struct Divider {
    pub rect: PaneRect,
    vertical: bool,
    path: Vec<bool>,
    extent: f32,
    origin: f32,
}

impl Divider {
    pub fn is_vertical(&self) -> bool {
        self.vertical
    }
}

#[derive(Debug, Clone)]
enum Node {
    Leaf(PaneId),
    Split { axis: SplitAxis, ratio: f32, first: Box<Node>, second: Box<Node> },
}

#[derive(Debug, Clone)]
pub struct Layout {
    root: Node,
}

pub struct LayoutResult {
    pub panes: Vec<(PaneId, PaneRect)>,
    pub dividers: Vec<Divider>,
}

impl Layout {
    pub fn new(id: PaneId) -> Self {
        Self { root: Node::Leaf(id) }
    }

    pub fn is_single(&self) -> bool {
        matches!(self.root, Node::Leaf(_))
    }

    pub fn contains_pane(&self, id: PaneId) -> bool {
        Self::contains(&self.root, id)
    }

    pub fn split(&mut self, target: PaneId, new: PaneId, direction: PaneDirection) {
        if let Some(node) = Self::find_leaf_mut(&mut self.root, target) {
            let old = Node::Leaf(target);
            let added = Node::Leaf(new);
            let (first, second) = match direction {
                PaneDirection::Left | PaneDirection::Up => (added, old),
                PaneDirection::Right | PaneDirection::Down => (old, added),
            };
            *node = Node::Split {
                axis: direction.axis(),
                ratio: 0.5,
                first: Box::new(first),
                second: Box::new(second),
            };
        }
    }

    pub fn remove(&mut self, id: PaneId) {
        Self::remove_from(&mut self.root, id);
    }

    pub fn order(&self) -> Vec<PaneId> {
        let mut ids = Vec::new();
        Self::collect(&self.root, &mut ids);
        ids
    }

    pub fn compute(&self, area: PaneRect, divider: f32, min_size: (f32, f32)) -> LayoutResult {
        let mut result = LayoutResult { panes: Vec::new(), dividers: Vec::new() };
        let mut path = Vec::new();
        Self::compute_node(&self.root, area, divider, min_size, &mut path, &mut result);
        result
    }

    pub fn resize(&mut self, id: PaneId, direction: PaneDirection, delta: f32) {
        let axis = direction.axis();
        let mut path = Vec::new();
        if !Self::path_to(&self.root, id, &mut path) {
            return;
        }

        let mut node = &self.root;
        let mut nearest: Option<usize> = None;
        for (depth, &second) in path.iter().enumerate() {
            if let Node::Split { axis: split_axis, first, second: second_node, .. } = node {
                if *split_axis == axis {
                    nearest = Some(depth);
                }
                node = if second { second_node } else { first };
            }
        }

        let Some(depth) = nearest else { return };
        let mut node = &mut self.root;
        for &second in &path[..depth] {
            if let Node::Split { first, second: second_node, .. } = node {
                node = if second { second_node } else { first };
            }
        }

        if let Node::Split { ratio, .. } = node {
            let sign = match direction {
                PaneDirection::Left | PaneDirection::Up => -1.,
                PaneDirection::Right | PaneDirection::Down => 1.,
            };
            *ratio = (*ratio + sign * delta).clamp(0.05, 0.95);
        }
    }

    pub fn set_divider(&mut self, divider: &Divider, position: f32) {
        let mut node = &mut self.root;
        for &second in &divider.path {
            if let Node::Split { first, second: second_node, .. } = node {
                node = if second { second_node } else { first };
            }
        }

        if let Node::Split { ratio, .. } = node {
            if divider.extent > 0. {
                *ratio = ((position - divider.origin) / divider.extent).clamp(0.05, 0.95);
            }
        }
    }

    pub fn equalize(&mut self) {
        Self::equalize_node(&mut self.root);
    }

    pub fn neighbor(
        panes: &[(PaneId, PaneRect)],
        from: PaneId,
        direction: PaneDirection,
    ) -> Option<PaneId> {
        let current = panes.iter().find(|(id, _)| *id == from)?.1;
        let eps = 1.;

        panes
            .iter()
            .filter(|(id, _)| *id != from)
            .filter_map(|(id, rect)| {
                let (gap, overlap) = match direction {
                    PaneDirection::Left => (
                        current.x - rect.right(),
                        overlap(current.y, current.bottom(), rect.y, rect.bottom()),
                    ),
                    PaneDirection::Right => (
                        rect.x - current.right(),
                        overlap(current.y, current.bottom(), rect.y, rect.bottom()),
                    ),
                    PaneDirection::Up => (
                        current.y - rect.bottom(),
                        overlap(current.x, current.right(), rect.x, rect.right()),
                    ),
                    PaneDirection::Down => (
                        rect.y - current.bottom(),
                        overlap(current.x, current.right(), rect.x, rect.right()),
                    ),
                };
                (gap >= -eps && overlap > 0.).then_some((*id, gap, overlap, *rect))
            })
            .min_by(|a, b| {
                a.1.partial_cmp(&b.1)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal))
                    .then(start_distance(&current, &a.3, direction)
                        .partial_cmp(&start_distance(&current, &b.3, direction))
                        .unwrap_or(std::cmp::Ordering::Equal))
            })
            .map(|(id, ..)| id)
    }

    fn find_leaf_mut(node: &mut Node, id: PaneId) -> Option<&mut Node> {
        match node {
            Node::Leaf(leaf) if *leaf == id => Some(node),
            Node::Leaf(_) => None,
            Node::Split { first, second, .. } => {
                if Self::contains(first, id) {
                    Self::find_leaf_mut(first, id)
                } else {
                    Self::find_leaf_mut(second, id)
                }
            },
        }
    }

    fn contains(node: &Node, id: PaneId) -> bool {
        match node {
            Node::Leaf(leaf) => *leaf == id,
            Node::Split { first, second, .. } => {
                Self::contains(first, id) || Self::contains(second, id)
            },
        }
    }

    fn remove_from(node: &mut Node, id: PaneId) -> bool {
        let Node::Split { first, second, .. } = node else { return false };

        let replacement = if matches!(**first, Node::Leaf(leaf) if leaf == id) {
            Some(std::mem::replace(&mut **second, Node::Leaf(0)))
        } else if matches!(**second, Node::Leaf(leaf) if leaf == id) {
            Some(std::mem::replace(&mut **first, Node::Leaf(0)))
        } else {
            None
        };

        match replacement {
            Some(replacement) => {
                *node = replacement;
                true
            },
            None => Self::remove_from(first, id) || Self::remove_from(second, id),
        }
    }

    fn collect(node: &Node, ids: &mut Vec<PaneId>) {
        match node {
            Node::Leaf(id) => ids.push(*id),
            Node::Split { first, second, .. } => {
                Self::collect(first, ids);
                Self::collect(second, ids);
            },
        }
    }

    fn path_to(node: &Node, id: PaneId, path: &mut Vec<bool>) -> bool {
        match node {
            Node::Leaf(leaf) => *leaf == id,
            Node::Split { first, second, .. } => {
                path.push(false);
                if Self::path_to(first, id, path) {
                    return true;
                }
                path.pop();
                path.push(true);
                if Self::path_to(second, id, path) {
                    return true;
                }
                path.pop();
                false
            },
        }
    }

    fn weight(node: &Node, axis: SplitAxis) -> f32 {
        match node {
            Node::Leaf(_) => 1.,
            Node::Split { axis: split_axis, first, second, .. } if *split_axis == axis => {
                Self::weight(first, axis) + Self::weight(second, axis)
            },
            Node::Split { .. } => 1.,
        }
    }

    fn equalize_node(node: &mut Node) {
        if let Node::Split { axis, ratio, first, second } = node {
            let first_weight = Self::weight(first, *axis);
            let second_weight = Self::weight(second, *axis);
            *ratio = first_weight / (first_weight + second_weight);
            Self::equalize_node(first);
            Self::equalize_node(second);
        }
    }

    fn compute_node(
        node: &Node,
        area: PaneRect,
        divider: f32,
        min_size: (f32, f32),
        path: &mut Vec<bool>,
        result: &mut LayoutResult,
    ) {
        match node {
            Node::Leaf(id) => result.panes.push((*id, area)),
            Node::Split { axis, ratio, first, second } => {
                let (extent, min) = match axis {
                    SplitAxis::Horizontal => (area.width, min_size.0),
                    SplitAxis::Vertical => (area.height, min_size.1),
                };
                let available = (extent - divider).max(0.);
                let mut first_size = (available * ratio).round();
                if available >= 2. * min {
                    first_size = first_size.clamp(min, available - min);
                }
                let second_size = (available - first_size).max(0.);

                let (first_rect, divider_rect, second_rect, origin) = match axis {
                    SplitAxis::Horizontal => (
                        PaneRect::new(area.x, area.y, first_size, area.height),
                        PaneRect::new(area.x + first_size, area.y, divider, area.height),
                        PaneRect::new(
                            area.x + first_size + divider,
                            area.y,
                            second_size,
                            area.height,
                        ),
                        area.x,
                    ),
                    SplitAxis::Vertical => (
                        PaneRect::new(area.x, area.y, area.width, first_size),
                        PaneRect::new(area.x, area.y + first_size, area.width, divider),
                        PaneRect::new(
                            area.x,
                            area.y + first_size + divider,
                            area.width,
                            second_size,
                        ),
                        area.y,
                    ),
                };

                result.dividers.push(Divider {
                    rect: divider_rect,
                    vertical: *axis == SplitAxis::Horizontal,
                    path: path.clone(),
                    extent: available,
                    origin,
                });

                path.push(false);
                Self::compute_node(first, first_rect, divider, min_size, path, result);
                path.pop();
                path.push(true);
                Self::compute_node(second, second_rect, divider, min_size, path, result);
                path.pop();
            },
        }
    }
}

fn overlap(a_start: f32, a_end: f32, b_start: f32, b_end: f32) -> f32 {
    (a_end.min(b_end) - a_start.max(b_start)).max(0.)
}

fn start_distance(current: &PaneRect, rect: &PaneRect, direction: PaneDirection) -> f32 {
    match direction {
        PaneDirection::Left | PaneDirection::Right => (rect.y - current.y).abs(),
        PaneDirection::Up | PaneDirection::Down => (rect.x - current.x).abs(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: PaneRect = PaneRect { x: 0., y: 0., width: 1001., height: 601. };

    #[test]
    fn split_and_remove() {
        let mut layout = Layout::new(0);
        layout.split(0, 1, PaneDirection::Right);
        layout.split(1, 2, PaneDirection::Down);
        assert_eq!(layout.order(), vec![0, 1, 2]);

        let result = layout.compute(AREA, 1., (10., 10.));
        assert_eq!(result.panes.len(), 3);
        assert_eq!(result.dividers.len(), 2);
        assert_eq!(result.panes[0].1, PaneRect::new(0., 0., 500., 601.));
        assert_eq!(result.panes[1].1, PaneRect::new(501., 0., 500., 300.));
        assert_eq!(result.panes[2].1, PaneRect::new(501., 301., 500., 300.));

        layout.remove(1);
        assert_eq!(layout.order(), vec![0, 2]);
        layout.remove(2);
        assert!(layout.is_single());
        assert_eq!(layout.order(), vec![0]);
    }

    #[test]
    fn split_left_puts_new_pane_first() {
        let mut layout = Layout::new(0);
        layout.split(0, 1, PaneDirection::Left);
        assert_eq!(layout.order(), vec![1, 0]);
    }

    #[test]
    fn neighbors() {
        let mut layout = Layout::new(0);
        layout.split(0, 1, PaneDirection::Right);
        layout.split(1, 2, PaneDirection::Down);
        let panes = layout.compute(AREA, 1., (10., 10.)).panes;

        assert_eq!(Layout::neighbor(&panes, 0, PaneDirection::Right), Some(1));
        assert_eq!(Layout::neighbor(&panes, 2, PaneDirection::Left), Some(0));
        assert_eq!(Layout::neighbor(&panes, 1, PaneDirection::Down), Some(2));
        assert_eq!(Layout::neighbor(&panes, 2, PaneDirection::Up), Some(1));
        assert_eq!(Layout::neighbor(&panes, 0, PaneDirection::Left), None);
    }

    #[test]
    fn resize_and_equalize() {
        let mut layout = Layout::new(0);
        layout.split(0, 1, PaneDirection::Right);
        layout.split(1, 2, PaneDirection::Right);

        layout.resize(0, PaneDirection::Right, 0.1);
        let panes = layout.compute(AREA, 1., (10., 10.)).panes;
        assert_eq!(panes[0].1.width, 600.);

        layout.resize(1, PaneDirection::Down, 0.1);
        let panes_after = layout.compute(AREA, 1., (10., 10.)).panes;
        assert_eq!(panes, panes_after);

        layout.equalize();
        let panes = layout.compute(AREA, 2., (10., 10.)).panes;
        assert_eq!(panes[0].1.width, 333.);
        assert_eq!(panes[1].1.width, 332.);
        assert_eq!(panes[2].1.width, 332.);
    }

    #[test]
    fn tab_index_at() {
        let geometry = TabBarGeometry::new(1000., 56., 140., 3, 20.);
        assert_eq!(geometry.tab_index_at(0.), Some(0));
        assert_eq!(geometry.tab_index_at(140. + 265.), Some(0));
        assert_eq!(geometry.tab_index_at(140. + 266.), Some(1));
        assert_eq!(geometry.tab_index_at(999.), Some(2));
    }

    #[test]
    fn tab_bar_geometry() {
        let geometry = TabBarGeometry::new(1000., 56., 140., 3, 20.);
        assert_eq!(geometry.tabs.len(), 3);
        assert_eq!(geometry.tabs[0], PaneRect::new(140., 0., 266., 56.));
        assert_eq!(geometry.tabs[2].x, 140. + 2. * 266.);
        assert_eq!(geometry.new_tab, PaneRect::new(140. + 3. * 266., 0., 60., 56.));
        assert_eq!(geometry.close_button(0, 20.), Some(PaneRect::new(346., 0., 60., 56.)));
        assert!(geometry.close_button(3, 20.).is_none());
        assert_eq!(geometry.hit(150., 10., 20.), Some(TabBarHover::Tab(0)));
        assert_eq!(geometry.hit(400., 10., 20.), Some(TabBarHover::Close(0)));
        assert_eq!(geometry.hit(950., 10., 20.), Some(TabBarHover::NewTab));
        assert_eq!(geometry.hit(50., 10., 20.), None);
    }

    #[test]
    fn divider_drag() {
        let mut layout = Layout::new(0);
        layout.split(0, 1, PaneDirection::Down);
        let result = layout.compute(AREA, 1., (10., 10.));
        let divider = result.dividers[0].clone();
        assert!(!divider.is_vertical());

        layout.set_divider(&divider, 150.);
        let panes = layout.compute(AREA, 1., (10., 10.)).panes;
        assert_eq!(panes[0].1.height, 150.);
    }
}
