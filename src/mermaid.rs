//! A native renderer for Mermaid flowcharts.
//!
//! Mermaid's grammar is large. Folio Press supports the flowchart family well — the
//! syntax people actually put in READMEs and design notes — and turns it into
//! vector Typst shapes at print resolution. Unsupported diagram kinds fail with
//! a readable message and the preview shows the source instead.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

const NODE_FONT: f32 = 9.2;
const EDGE_FONT: f32 = 8.0;
const RANK_GAP: f32 = 56.0;
const NODE_GAP: f32 = 38.0;
const PADDING: f32 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Direction {
    TopDown,
    BottomUp,
    LeftRight,
    RightLeft,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Rect,
    Round,
    Stadium,
    Subroutine,
    Cylinder,
    Circle,
    DoubleCircle,
    Diamond,
    Hexagon,
    Parallelogram,
    Trapezoid,
    Asymmetric,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LineKind {
    Solid,
    Dotted,
    Thick,
    Invisible,
}

#[derive(Clone, Debug)]
struct Node {
    #[allow(dead_code)]
    id: String,
    label: String,
    shape: Shape,
    style: Style,
    defined: bool,
}

#[derive(Clone, Debug, Default)]
struct Style {
    fill: Option<String>,
    stroke: Option<String>,
    color: Option<String>,
    stroke_width: Option<f32>,
}

impl Style {
    fn merge(&mut self, other: &Style) {
        if other.fill.is_some() {
            self.fill = other.fill.clone();
        }
        if other.stroke.is_some() {
            self.stroke = other.stroke.clone();
        }
        if other.color.is_some() {
            self.color = other.color.clone();
        }
        if other.stroke_width.is_some() {
            self.stroke_width = other.stroke_width;
        }
    }
}

#[derive(Clone, Debug)]
struct Edge {
    from: usize,
    to: usize,
    label: String,
    kind: LineKind,
    arrow_end: bool,
}

#[derive(Clone, Debug)]
struct Group {
    title: String,
    members: HashSet<usize>,
    #[allow(dead_code)]
    depth: usize,
}

#[derive(Clone, Debug)]
struct Parsed {
    direction: Direction,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    groups: Vec<Group>,
}

#[derive(Clone, Debug)]
struct LaidNode {
    label: String,
    shape: Shape,
    style: Style,
    width: f32,
    height: f32,
    x: f32,
    y: f32,
    rank: usize,
    virtual_node: bool,
}

#[derive(Clone, Debug)]
struct Route {
    edge: Edge,
    chain: Vec<usize>,
}

fn parse(source: &str) -> Result<Parsed, String> {
    let mut nodes: Vec<Node> = Vec::new();
    let mut node_index: HashMap<String, usize> = HashMap::new();
    let mut edges: Vec<Edge> = Vec::new();
    let mut groups: Vec<Group> = Vec::new();
    let mut group_stack: Vec<usize> = Vec::new();
    let mut classes: HashMap<String, Style> = HashMap::new();
    let mut node_classes: HashMap<usize, Vec<String>> = HashMap::new();
    let mut direction = Direction::TopDown;
    let mut seen_header = false;

    for raw_line in source.lines() {
        let mut line = raw_line.trim();
        if line.is_empty() || line.starts_with("%%") {
            continue;
        }
        if let Some(rest) = line.strip_prefix("%%{") {
            let _ = rest;
            continue;
        }
        // Some documents indent the diagram inside a list. Mermaid tolerates it.
        while line.starts_with(' ') || line.starts_with('\t') {
            line = line.trim_start();
        }
        if !seen_header {
            let mut parts = line.split_whitespace();
            let kind = parts.next().unwrap_or("");
            if !matches!(
                kind,
                "flowchart" | "graph" | "flowchart-elk" | "flowchart-v2"
            ) {
                return Err(format!(
                    "暂不支持 “{kind}” 图；Folio Press 目前支持 Mermaid 流程图（flowchart / graph）。"
                ));
            }
            direction = match parts.next().unwrap_or("TD").to_uppercase().as_str() {
                "BT" => Direction::BottomUp,
                "LR" => Direction::LeftRight,
                "RL" => Direction::RightLeft,
                _ => Direction::TopDown,
            };
            seen_header = true;
            continue;
        }

        if let Some(rest) = line.strip_prefix("subgraph") {
            let rest = rest.trim();
            let title = parse_group_title(rest);
            groups.push(Group {
                title,
                members: HashSet::new(),
                depth: group_stack.len(),
            });
            group_stack.push(groups.len() - 1);
            continue;
        }
        if line == "end" {
            group_stack.pop();
            continue;
        }
        if let Some(rest) = line.strip_prefix("classDef") {
            parse_class_def(rest.trim(), &mut classes);
            continue;
        }
        if let Some(rest) = line.strip_prefix("class ") {
            let rest = rest.trim();
            let mut parts = rest.splitn(2, char::is_whitespace);
            let ids = parts.next().unwrap_or("");
            let class_name = parts.next().unwrap_or("").trim();
            for id in ids.split(',') {
                if let Some(&ix) = node_index.get(id.trim()) {
                    node_classes
                        .entry(ix)
                        .or_default()
                        .push(class_name.to_owned());
                }
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("style ") {
            parse_style_directive(rest.trim(), &mut nodes, &node_index);
            continue;
        }
        if line.starts_with("linkStyle")
            || line.starts_with("click ")
            || line.starts_with("direction ")
            || line.starts_with("accTitle")
            || line.starts_with("accDescr")
        {
            continue;
        }

        for statement in split_statements(line) {
            parse_statement(
                statement,
                &mut nodes,
                &mut node_index,
                &mut edges,
                &group_stack,
                &mut groups,
            )?;
        }
    }

    if !seen_header {
        return Err("不是 Mermaid 流程图：缺少 flowchart / graph 声明".into());
    }

    // Apply class definitions after all nodes exist (class may precede classDef).
    for (ix, names) in node_classes {
        for name in names {
            if let Some(style) = classes.get(&name) {
                if let Some(node) = nodes.get_mut(ix) {
                    node.style.merge(style);
                }
            }
        }
    }

    Ok(Parsed {
        direction,
        nodes,
        edges,
        groups,
    })
}

fn split_statements(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut in_quote = false;
    let mut bracket = 0_i32;
    for (i, c) in line.char_indices() {
        match c {
            '"' => in_quote = !in_quote,
            '[' | '(' | '{' if !in_quote => bracket += 1,
            ']' | ')' | '}' if !in_quote => bracket -= 1,
            ';' if !in_quote && bracket == 0 => {
                out.push(line[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    if start < line.len() {
        out.push(line[start..].trim());
    }
    out.retain(|s| !s.is_empty());
    out
}

fn parse_statement(
    line: &str,
    nodes: &mut Vec<Node>,
    node_index: &mut HashMap<String, usize>,
    edges: &mut Vec<Edge>,
    group_stack: &[usize],
    groups: &mut [Group],
) -> Result<(), String> {
    let mut pos = skip_ws(line, 0);
    if pos >= line.len() {
        return Ok(());
    }
    let (id, shape, label, _class, next) = parse_node(line, pos)?;
    let mut current = intern_node(id, shape, label, nodes, node_index);
    for &g in group_stack {
        groups[g].members.insert(current);
    }
    pos = next;
    loop {
        pos = skip_ws(line, pos);
        if pos >= line.len() || line[pos..].starts_with(';') {
            break;
        }
        let (mut link, next_pos) = parse_link(line, pos)?;
        pos = skip_ws(line, next_pos);
        if pos < line.len() && line[pos..].starts_with('|') {
            if let Some(end) = line[pos + 1..].find('|') {
                link.label = line[pos + 1..pos + 1 + end].trim().to_owned();
                pos = skip_ws(line, pos + 1 + end + 1);
            }
        }
        if pos >= line.len() {
            return Err("连线缺少目标节点".into());
        }
        let (to_id, to_shape, to_label, _to_class, after) = parse_node(line, pos)?;
        let to_ix = intern_node(to_id, to_shape, to_label, nodes, node_index);
        for &g in group_stack {
            groups[g].members.insert(to_ix);
        }
        edges.push(Edge {
            from: current,
            to: to_ix,
            label: std::mem::take(&mut link.label),
            kind: link.kind,
            arrow_end: link.arrow_end,
        });
        current = to_ix;
        pos = after;
    }
    Ok(())
}

fn intern_node(
    id: String,
    shape: Option<Shape>,
    label: Option<String>,
    nodes: &mut Vec<Node>,
    node_index: &mut HashMap<String, usize>,
) -> usize {
    if let Some(&ix) = node_index.get(&id) {
        if shape.is_some() || label.is_some() {
            nodes[ix].shape = shape.unwrap_or(nodes[ix].shape);
            nodes[ix].label = label.unwrap_or_else(|| nodes[ix].label.clone());
            nodes[ix].defined = true;
        }
        ix
    } else {
        let ix = nodes.len();
        let defined = shape.is_some() || label.is_some();
        nodes.push(Node {
            id: id.clone(),
            label: label.unwrap_or_else(|| id.clone()),
            shape: shape.unwrap_or(Shape::Rect),
            style: Style::default(),
            defined,
        });
        node_index.insert(id, ix);
        ix
    }
}
#[derive(Default, Clone)]
struct LinkToken {
    kind: LineKind,
    label: String,
    arrow_end: bool,
}

impl Default for LineKind {
    fn default() -> Self {
        LineKind::Solid
    }
}

fn parse_link(line: &str, pos: usize) -> Result<(LinkToken, usize), String> {
    let rest = &line[pos..];
    let fixed: &[(&str, LineKind, bool, bool, bool, bool)] = &[
        ("<-.->", LineKind::Dotted, true, true, false, false),
        ("<-->", LineKind::Solid, true, true, false, false),
        ("<==>", LineKind::Thick, true, true, false, false),
        ("-.->", LineKind::Dotted, false, true, false, false),
        ("-.-", LineKind::Dotted, false, false, false, false),
        ("-->", LineKind::Solid, false, true, false, false),
        ("---", LineKind::Solid, false, false, false, false),
        ("==>", LineKind::Thick, false, true, false, false),
        ("===", LineKind::Thick, false, false, false, false),
        ("--o", LineKind::Solid, false, true, true, false),
        ("--x", LineKind::Solid, false, true, false, true),
        ("~~~", LineKind::Invisible, false, false, false, false),
    ];
    for (pat, kind, _start, end, _circle, _cross) in fixed {
        if rest.starts_with(pat) {
            return Ok((
                LinkToken {
                    kind: *kind,
                    arrow_end: *end,
                    label: String::new(),
                },
                pos + pat.len(),
            ));
        }
    }
    if let Some(after) = rest.strip_prefix("--") {
        // A labelled link: `-- text -->`, `-- text ---`, ...
        if let Some((label, len, kind, arrow_end)) = find_labeled_terminator(after, "-") {
            return Ok((
                LinkToken {
                    kind,
                    arrow_end,
                    label,
                    ..LinkToken::default()
                },
                pos + 2 + len,
            ));
        }
    }
    if let Some(after) = rest.strip_prefix("==") {
        if let Some((label, len, kind, arrow_end)) = find_labeled_terminator(after, "=") {
            return Ok((
                LinkToken {
                    kind,
                    arrow_end,
                    label,
                    ..LinkToken::default()
                },
                pos + 2 + len,
            ));
        }
    }
    if let Some(after) = rest.strip_prefix("-.") {
        if let Some((label, len)) = find_dotted_terminator(after) {
            return Ok((
                LinkToken {
                    kind: LineKind::Dotted,
                    arrow_end: true,
                    label,
                    ..LinkToken::default()
                },
                pos + 2 + len,
            ));
        }
    }
    Err(format!(
        "无法识别的连线：{}",
        rest.chars().take(30).collect::<String>()
    ))
}

fn find_labeled_terminator(after: &str, marker: &str) -> Option<(String, usize, LineKind, bool)> {
    let terminators: &[(&str, LineKind, bool)] = match marker {
        "-" => &[
            ("-->", LineKind::Solid, true),
            ("---", LineKind::Solid, false),
            ("--o", LineKind::Solid, true),
            ("--x", LineKind::Solid, true),
        ],
        _ => &[
            ("==>", LineKind::Thick, true),
            ("===", LineKind::Thick, false),
        ],
    };
    let mut best: Option<(usize, &str, LineKind, bool)> = None;
    for &(term, kind, arrow) in terminators {
        if let Some(ix) = after.find(term) {
            if best.is_none_or(|(b, _, _, _)| ix < b) {
                best = Some((ix, term, kind, arrow));
            }
        }
    }
    let (ix, term, kind, arrow) = best?;
    Some((after[..ix].trim().to_owned(), ix + term.len(), kind, arrow))
}

fn find_dotted_terminator(after: &str) -> Option<(String, usize)> {
    let ix = after.find(".->")?;
    Some((after[..ix].trim().to_owned(), ix + 3))
}

fn parse_node(
    line: &str,
    pos: usize,
) -> Result<(String, Option<Shape>, Option<String>, Option<String>, usize), String> {
    let mut pos = skip_ws(line, pos);
    let start = pos;
    while pos < line.len() {
        let c = line[pos..].chars().next().unwrap();
        if c.is_alphanumeric() || c == '_' || c == '-' || c == '.' || c == ':' {
            if c == ':' && line[pos..].starts_with(":::") {
                break;
            }
            pos += c.len_utf8();
        } else {
            break;
        }
    }
    if start == pos {
        return Err("缺少节点名称".into());
    }
    let id = line[start..pos].trim().to_owned();
    pos = skip_ws(line, pos);
    let mut shape = None;
    let mut label = None;
    if pos < line.len() {
        let rest = &line[pos..];
        let matchers: &[(&str, &str, Shape)] = &[
            ("((", "))", Shape::Circle),
            ("([", "])", Shape::Stadium),
            ("[[", "]]", Shape::Subroutine),
            ("[(", ")]", Shape::Cylinder),
            ("{{", "}}", Shape::Hexagon),
            ("[/", "/]", Shape::Parallelogram),
            ("[\\", "\\]", Shape::Trapezoid),
            ("[", "]", Shape::Rect),
            ("(", ")", Shape::Round),
            ("{", "}", Shape::Diamond),
            (">", "]", Shape::Asymmetric),
        ];
        for &(open, close, candidate) in matchers {
            if rest.starts_with(open) {
                let inner_start = pos + open.len();
                if let Some(end_rel) = line[inner_start..].find(close) {
                    let end = inner_start + end_rel;
                    let raw = line[inner_start..end].trim();
                    label = Some(clean_label(raw));
                    shape = Some(candidate);
                    pos = end + close.len();
                    break;
                }
            }
        }
    }
    // `((( ... )))` is a double circle.
    if shape == Some(Shape::Circle) {
        if line[pos..].starts_with(')') {
            shape = Some(Shape::DoubleCircle);
            pos += 1;
        }
    }
    pos = skip_ws(line, pos);
    let mut class = None;
    if line[pos..].starts_with(":::") {
        let class_start = pos + 3;
        let mut end = class_start;
        while end < line.len() {
            let c = line[end..].chars().next().unwrap();
            if c.is_alphanumeric() || c == '_' || c == '-' {
                end += c.len_utf8();
            } else {
                break;
            }
        }
        if end > class_start {
            class = Some(line[class_start..end].to_owned());
            pos = end;
        }
    }
    Ok((id, shape, label, class, pos))
}

fn parse_group_title(rest: &str) -> String {
    let rest = rest.trim();
    if let Some(open) = rest.find(['[', '(', '{']) {
        if let Some(close) = rest[open + 1..].find([']', ')', '}']) {
            return clean_label(&rest[open + 1..open + 1 + close]);
        }
    }
    rest.split_whitespace()
        .skip(if rest.contains(' ') { 1 } else { 0 })
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_owned()
        .replace('_', " ")
}

fn clean_label(raw: &str) -> String {
    let mut s = raw.trim();
    if (s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')) {
        s = &s[1..s.len().saturating_sub(1)];
    }
    let s = s
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("<br>", "\n")
        .replace("<BR/>", "\n")
        .replace("<BR>", "\n");
    let mut out = String::new();
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&nbsp;", " ")
        .trim()
        .to_owned()
}

fn parse_class_def(rest: &str, classes: &mut HashMap<String, Style>) {
    let mut parts = rest.splitn(2, char::is_whitespace);
    let name = parts.next().unwrap_or("");
    let style = parse_style(parts.next().unwrap_or(""));
    classes.insert(name.to_owned(), style);
}

fn parse_style_directive(rest: &str, nodes: &mut [Node], node_index: &HashMap<String, usize>) {
    let mut parts = rest.splitn(2, char::is_whitespace);
    let id = parts.next().unwrap_or("");
    let style = parse_style(parts.next().unwrap_or(""));
    if let Some(&ix) = node_index.get(id) {
        nodes[ix].style.merge(&style);
    }
}

fn parse_style(raw: &str) -> Style {
    let mut style = Style::default();
    for part in raw.split(',') {
        let Some((key, value)) = part.split_once(':') else {
            continue;
        };
        let value = value.trim().trim_end_matches("px").trim();
        match key.trim() {
            "fill" => style.fill = color_hex(value),
            "stroke" => style.stroke = color_hex(value),
            "color" => style.color = color_hex(value),
            "stroke-width" => style.stroke_width = value.parse().ok(),
            _ => {}
        }
    }
    style
}

fn color_hex(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.starts_with('#') {
        let hex = raw.trim_start_matches('#');
        if hex.len() == 3 {
            let mut out = String::from("#");
            for c in hex.chars() {
                out.push(c);
                out.push(c);
            }
            return Some(out);
        }
        if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(format!("#{hex}"));
        }
        return None;
    }
    if let Some(inner) = raw.strip_prefix("rgb(").and_then(|s| s.strip_suffix(')')) {
        let nums: Vec<u8> = inner
            .split(',')
            .filter_map(|s| s.trim().parse().ok())
            .collect();
        if nums.len() == 3 {
            return Some(format!("#{:02x}{:02x}{:02x}", nums[0], nums[1], nums[2]));
        }
    }
    let named = match raw.to_ascii_lowercase().as_str() {
        "white" => "#ffffff",
        "black" => "#111111",
        "red" => "#d64545",
        "green" => "#3f7358",
        "blue" => "#3f628f",
        "yellow" => "#e0b84c",
        "orange" => "#d98a3a",
        "gray" | "grey" => "#888888",
        "lightgray" | "lightgrey" => "#dddddd",
        "pink" => "#e8b4c4",
        "purple" => "#67518c",
        "teal" => "#3d8078",
        "navy" => "#2f4266",
        "brown" => "#8a5a3c",
        "cyan" => "#4aa8b5",
        "magenta" => "#b44f8a",
        _ => return None,
    };
    Some(named.to_owned())
}

fn skip_ws(s: &str, mut pos: usize) -> usize {
    while pos < s.len() {
        let c = s[pos..].chars().next().unwrap();
        if c.is_whitespace() {
            pos += c.len_utf8();
        } else if s[pos..].starts_with("%%") {
            return s.len();
        } else {
            break;
        }
    }
    pos
}

// ---------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------

fn layout(parsed: &Parsed) -> (Vec<LaidNode>, Vec<Route>, Vec<Group>) {
    let n = parsed.nodes.len();
    let mut sizes: Vec<(f32, f32)> = Vec::with_capacity(n);
    let mut laid: Vec<LaidNode> = Vec::with_capacity(n);
    for node in &parsed.nodes {
        let (w, h) = node_size(&node.label, node.shape);
        sizes.push((w, h));
        laid.push(LaidNode {
            label: node.label.clone(),
            shape: node.shape,
            style: node.style.clone(),
            width: w,
            height: h,
            x: 0.0,
            y: 0.0,
            rank: 0,
            virtual_node: false,
        });
    }

    // Break cycles with a DFS. Reversing a back edge gives a DAG whose longest
    // path produces a clean layered drawing.
    let mut reversed = vec![false; parsed.edges.len()];
    let mut adjacency: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (ix, edge) in parsed.edges.iter().enumerate() {
        adjacency[edge.from].push(ix);
    }
    let mut color = vec![0_u8; n];
    fn dfs(
        v: usize,
        adjacency: &[Vec<usize>],
        edges: &[Edge],
        color: &mut [u8],
        reversed: &mut [bool],
    ) {
        color[v] = 1;
        for &e in &adjacency[v] {
            let to = edges[e].to;
            if color[to] == 1 {
                reversed[e] = true;
            } else if color[to] == 0 {
                dfs(to, adjacency, edges, color, reversed);
            }
        }
        color[v] = 2;
    }
    for v in 0..n {
        if color[v] == 0 {
            dfs(v, &adjacency, &parsed.edges, &mut color, &mut reversed);
        }
    }

    let mut dag: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut indeg = vec![0_usize; n];
    for (ix, edge) in parsed.edges.iter().enumerate() {
        let (a, b) = if reversed[ix] {
            (edge.to, edge.from)
        } else {
            (edge.from, edge.to)
        };
        dag[a].push(b);
        indeg[b] += 1;
    }
    let mut rank = vec![0_usize; n];
    let mut queue: std::collections::VecDeque<usize> = (0..n).filter(|&v| indeg[v] == 0).collect();
    while let Some(v) = queue.pop_front() {
        for &to in &dag[v] {
            rank[to] = rank[to].max(rank[v] + 1);
            indeg[to] -= 1;
            if indeg[to] == 0 {
                queue.push_back(to);
            }
        }
    }
    let max_rank = rank.iter().copied().max().unwrap_or(0);

    // Layers contain real and virtual nodes. Virtual nodes preserve the path
    // of edges that span more than one rank, giving the ordering pass
    // something to aim at and the router a sensible corridor.
    let mut layers: Vec<Vec<usize>> = vec![Vec::new(); max_rank + 1];
    for (v, &r) in rank.iter().enumerate() {
        laid[v].rank = r;
        layers[r].push(v);
    }
    let mut routes: Vec<Route> = Vec::new();
    let mut segments: Vec<(usize, usize)> = Vec::new();
    for (ix, edge) in parsed.edges.iter().enumerate() {
        let (a, b) = if reversed[ix] {
            (edge.to, edge.from)
        } else {
            (edge.from, edge.to)
        };
        let mut chain = vec![a];
        if rank[b] > rank[a] + 1 {
            let mut prev = a;
            for r in (rank[a] + 1)..rank[b] {
                let v = laid.len();
                laid.push(LaidNode {
                    label: String::new(),
                    shape: Shape::Rect,
                    style: Style::default(),
                    width: 2.0,
                    height: 2.0,
                    x: 0.0,
                    y: 0.0,
                    rank: r,
                    virtual_node: true,
                });
                sizes.push((2.0, 2.0));
                layers[r].push(v);
                chain.push(v);
                segments.push((prev, v));
                prev = v;
            }
            chain.push(b);
            segments.push((prev, b));
        } else {
            chain.push(b);
            segments.push((a, b));
        }
        routes.push(Route {
            edge: edge.clone(),
            chain,
        });
    }

    // Initial ordering: definition order for real nodes.
    for layer in &mut layers {
        layer.sort_by_key(|&v| (laid[v].virtual_node, v));
    }
    let neighbors = {
        let mut adj: Vec<Vec<usize>> = vec![Vec::new(); laid.len()];
        for &(a, b) in &segments {
            adj[a].push(b);
            adj[b].push(a);
        }
        adj
    };
    for pass in 0..10 {
        let down = pass % 2 == 0;
        let range: Vec<usize> = if down {
            (1..layers.len()).collect()
        } else {
            (0..layers.len().saturating_sub(1)).rev().collect()
        };
        for r in range {
            let adjacent = if down { r - 1 } else { r + 1 };
            let mut order: HashMap<usize, usize> = HashMap::new();
            for (i, &v) in layers[adjacent].iter().enumerate() {
                order.insert(v, i);
            }
            let mut current: Vec<(usize, f32, usize)> = layers[r]
                .iter()
                .enumerate()
                .map(|(i, &v)| {
                    let mut sum = 0.0;
                    let mut count = 0;
                    for &nb in &neighbors[v] {
                        if let Some(&pos) = order.get(&nb) {
                            sum += pos as f32;
                            count += 1;
                        }
                    }
                    let bary = if count == 0 {
                        i as f32
                    } else {
                        sum / count as f32
                    };
                    (v, bary, i)
                })
                .collect();
            current.sort_by(|a, b| {
                a.1.partial_cmp(&b.1)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(a.2.cmp(&b.2))
            });
            layers[r] = current.into_iter().map(|(v, _, _)| v).collect();
        }
    }

    // Assign coordinates in flow space: rank axis and cross axis.
    let mut rank_extent = vec![0.0_f32; layers.len()];
    for (r, layer) in layers.iter().enumerate() {
        for &v in layer {
            let vertical = matches!(parsed.direction, Direction::TopDown | Direction::BottomUp);
            let extent = if vertical {
                laid[v].height
            } else {
                laid[v].width
            };
            rank_extent[r] = rank_extent[r].max(extent);
        }
    }
    let mut rank_pos = vec![0.0_f32; layers.len()];
    let mut cursor = 0.0;
    for (r, _layer) in layers.iter().enumerate() {
        rank_pos[r] = cursor + rank_extent[r] / 2.0;
        cursor += rank_extent[r] + RANK_GAP;
    }
    let total_rank = (cursor - RANK_GAP).max(1.0);
    for (r, layer) in layers.iter().enumerate() {
        let cross_total: f32 = layer
            .iter()
            .map(|&v| {
                if matches!(parsed.direction, Direction::TopDown | Direction::BottomUp) {
                    laid[v].width
                } else {
                    laid[v].height
                }
            })
            .sum::<f32>()
            + NODE_GAP * layer.len().saturating_sub(1) as f32;
        let mut cross = -cross_total / 2.0;
        for &v in layer {
            let w = laid[v].width;
            let h = laid[v].height;
            let cross_size = if matches!(parsed.direction, Direction::TopDown | Direction::BottomUp)
            {
                w
            } else {
                h
            };
            let main_size = if matches!(parsed.direction, Direction::TopDown | Direction::BottomUp)
            {
                h
            } else {
                w
            };
            let _ = main_size;
            let cross_pos = cross + cross_size / 2.0;
            let main_pos = rank_pos[r];
            match parsed.direction {
                Direction::TopDown => {
                    laid[v].x = cross_pos;
                    laid[v].y = main_pos;
                }
                Direction::BottomUp => {
                    laid[v].x = cross_pos;
                    laid[v].y = total_rank - main_pos;
                }
                Direction::LeftRight => {
                    laid[v].x = main_pos;
                    laid[v].y = cross_pos;
                }
                Direction::RightLeft => {
                    laid[v].x = total_rank - main_pos;
                    laid[v].y = cross_pos;
                }
            }
            cross += cross_size + NODE_GAP;
        }
    }

    // Normalize extents, leaving air around the diagram and room for labels.
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for node in &laid {
        min_x = min_x.min(node.x - node.width / 2.0);
        min_y = min_y.min(node.y - node.height / 2.0);
        max_x = max_x.max(node.x + node.width / 2.0);
        max_y = max_y.max(node.y + node.height / 2.0);
    }
    let shift_x = PADDING - min_x;
    let shift_y = PADDING - min_y;
    for node in &mut laid {
        node.x += shift_x;
        node.y += shift_y;
    }
    let _ = (max_x, max_y);

    (laid, routes, parsed.groups.clone())
}

fn node_size(label: &str, shape: Shape) -> (f32, f32) {
    let lines = wrapped_lines(label, 26);
    let mut width = lines
        .iter()
        .map(|l| display_width(l) as f32 * NODE_FONT * 0.53)
        .fold(0.0_f32, f32::max);
    let line_count = lines.len().max(1) as f32;
    width = width.max(44.0);
    let mut height = line_count * NODE_FONT * 1.45 + 16.0;
    match shape {
        Shape::Diamond => {
            width = width * 1.55 + 26.0;
            height = height * 1.35 + 12.0;
        }
        Shape::Hexagon => {
            width += 32.0;
            height += 4.0;
        }
        Shape::Circle | Shape::DoubleCircle => {
            let side = (width.max(height) + 20.0).max(58.0);
            width = side;
            height = side;
        }
        Shape::Stadium | Shape::Round => {
            width += 22.0;
            height += 4.0;
        }
        Shape::Parallelogram | Shape::Trapezoid => {
            width += 34.0;
        }
        Shape::Subroutine => {
            width += 26.0;
        }
        Shape::Cylinder => {
            width += 10.0;
            height += 12.0;
        }
        _ => {}
    }
    (width + 28.0, height)
}

fn wrapped_lines(label: &str, max_chars: usize) -> Vec<String> {
    let mut out = Vec::new();
    for line in label.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut current = String::new();
        let mut width = 0;
        for word in line.split_whitespace() {
            let w = display_width(word);
            if width > 0 && width + 1 + w > max_chars {
                out.push(std::mem::take(&mut current));
                width = 0;
            }
            if width > 0 {
                current.push(' ');
                width += 1;
            }
            current.push_str(word);
            width += w;
        }
        if !current.is_empty() {
            out.push(current);
        }
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

fn display_width(text: &str) -> usize {
    text.chars().map(|c| if is_cjk(c) { 2 } else { 1 }).sum()
}

fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x2E80..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0x20000..=0x2FA1F
    )
}

// ---------------------------------------------------------------------------
// Typst emission
// ---------------------------------------------------------------------------

fn midpoint(points: &[(f32, f32)]) -> (f32, f32) {
    if points.is_empty() {
        return (0.0, 0.0);
    }
    if points.len() == 1 {
        return points[0];
    }
    let i = points.len() / 2 - 1;
    (
        (points[i].0 + points[i + 1].0) / 2.0,
        (points[i].1 + points[i + 1].1) / 2.0,
    )
}

struct Resolved {
    fill: String,
    stroke: String,
    text: String,
    stroke_width: Option<f32>,
}

fn resolved_style(shape: Shape, style: &Style, accent: &str) -> Resolved {
    let (default_fill, default_stroke) = match shape {
        Shape::Diamond => ("#f8eee9", accent),
        Shape::Stadium | Shape::Circle | Shape::DoubleCircle => ("#f4efe4", accent),
        Shape::Hexagon => ("#f7f3ea", "#9d927e"),
        _ => ("#fffdf8", "#b8af9f"),
    };
    Resolved {
        fill: style
            .fill
            .clone()
            .unwrap_or_else(|| default_fill.to_owned()),
        stroke: style
            .stroke
            .clone()
            .unwrap_or_else(|| default_stroke.to_owned()),
        text: style.color.clone().unwrap_or_else(|| "#2b2823".to_owned()),
        stroke_width: style.stroke_width,
    }
}

pub struct SvgDiagram {
    pub svg: String,
    pub width_pt: f32,
    pub height_pt: f32,
}

pub fn render_svg(
    source: &str,
    max_width_pt: f32,
    max_height_pt: f32,
    accent: &str,
) -> Result<SvgDiagram, String> {
    let parsed = parse(source)?;
    if parsed.nodes.is_empty() {
        return Err("流程图中没有节点".into());
    }
    let (nodes, routes, groups) = layout(&parsed);
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for node in &nodes {
        min_x = min_x.min(node.x - node.width / 2.0);
        min_y = min_y.min(node.y - node.height / 2.0);
        max_x = max_x.max(node.x + node.width / 2.0);
        max_y = max_y.max(node.y + node.height / 2.0);
    }
    let width = (max_x - min_x).max(40.0);
    let height = (max_y - min_y).max(30.0);
    let scale = (max_width_pt / width)
        .min(max_height_pt / height)
        .min(1.0)
        .max(0.2);
    let w = width * scale;
    let h = height * scale;
    let tx = |x: f32| (x - min_x) * scale;
    let ty = |y: f32| (y - min_y) * scale;
    let font = (NODE_FONT * scale).max(6.4);
    let edge_font = (EDGE_FONT * scale).max(5.9);
    let stroke = (1.0 * scale).max(0.55);

    let mut out = String::new();
    let _ = writeln!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w:.2}pt" height="{h:.2}pt" viewBox="0 0 {w:.2} {h:.2}">"#
    );
    let group_fill = blend_hex(accent, "#ffffff", 0.965);
    let group_stroke = blend_hex(accent, "#ffffff", 0.70);

    for group in groups.iter().filter(|g| !g.members.is_empty()) {
        let mut gmin_x = f32::INFINITY;
        let mut gmin_y = f32::INFINITY;
        let mut gmax_x = f32::NEG_INFINITY;
        let mut gmax_y = f32::NEG_INFINITY;
        for &m in &group.members {
            let node = &nodes[m];
            gmin_x = gmin_x.min(node.x - node.width / 2.0);
            gmin_y = gmin_y.min(node.y - node.height / 2.0);
            gmax_x = gmax_x.max(node.x + node.width / 2.0);
            gmax_y = gmax_y.max(node.y + node.height / 2.0);
        }
        if !gmin_x.is_finite() {
            continue;
        }
        let pad = 16.0;
        let x = tx(gmin_x - pad);
        let y = ty(gmin_y - pad - 12.0);
        let gw = (gmax_x - gmin_x + pad * 2.0) * scale;
        let gh = (gmax_y - gmin_y + pad * 2.0 + 12.0) * scale;
        let _ = writeln!(
            out,
            r#"<rect x="{x:.2}" y="{y:.2}" width="{gw:.2}" height="{gh:.2}" rx="6" fill="{group_fill}" stroke="{group_stroke}" stroke-width="0.65" stroke-dasharray="4 3"/>"#
        );
        let _ = writeln!(
            out,
            r#"<text x="{lx:.2}" y="{ly:.2}" font-family="Source Sans Pro, Noto Sans SC, Microsoft YaHei" font-size="{fs:.2}" fill='#7a7469'>{title}</text>"#,
            lx = tx(gmin_x - pad + 8.0),
            ly = ty(gmin_y - pad - 10.0),
            fs = (8.0 * scale).max(6.2),
            title = xml_escape(&group.title)
        );
    }

    for route in &routes {
        emit_svg_route(
            &mut out,
            route,
            &nodes,
            parsed.direction,
            &tx,
            &ty,
            edge_font,
            stroke,
        );
    }

    for node in &nodes {
        if node.virtual_node {
            continue;
        }
        emit_svg_node(&mut out, node, &tx, &ty, font, scale, accent);
    }

    out.push_str("</svg>\n");
    Ok(SvgDiagram {
        svg: out,
        width_pt: w,
        height_pt: h,
    })
}

fn emit_svg_node(
    out: &mut String,
    node: &LaidNode,
    tx: &impl Fn(f32) -> f32,
    ty: &impl Fn(f32) -> f32,
    font: f32,
    scale: f32,
    accent: &str,
) {
    let style = resolved_style(node.shape, &node.style, accent);
    let x = tx(node.x - node.width / 2.0);
    let y = ty(node.y - node.height / 2.0);
    let nw = node.width * scale;
    let nh = node.height * scale;
    let cx = x + nw / 2.0;
    let cy = y + nh / 2.0;
    let sw = (style.stroke_width.unwrap_or(1.0) * scale).max(0.55);
    let common = format!(
        r#"fill="{}" stroke="{}" stroke-width="{sw:.2}""#,
        xml_color(&style.fill),
        xml_color(&style.stroke)
    );
    match node.shape {
        Shape::Diamond => {
            let _ = writeln!(
                out,
                r#"<polygon points="{cx:.2},{y:.2} {x2:.2},{cy:.2} {cx:.2},{y2:.2} {x:.2},{cy:.2}" {common}/>"#,
                x2 = x + nw,
                y2 = y + nh
            );
        }
        Shape::Hexagon => {
            let cut = 14.0 * scale;
            let _ = writeln!(
                out,
                r#"<polygon points="{cut:.2},{y:.2} {x2:.2},{y:.2} {x3:.2},{cy:.2} {x2:.2},{y2:.2} {cut:.2},{y2:.2} {x:.2},{cy:.2}" {common}/>"#,
                x2 = x + nw - cut,
                x3 = x + nw,
                y2 = y + nh
            );
        }
        Shape::Parallelogram => {
            let cut = 14.0 * scale;
            let _ = writeln!(
                out,
                r#"<polygon points="{cx1:.2},{y:.2} {x2:.2},{y:.2} {x3:.2},{y2:.2} {x:.2},{y2:.2}" {common}/>"#,
                cx1 = x + cut,
                x2 = x + nw,
                x3 = x + nw - cut,
                y2 = y + nh
            );
        }
        Shape::Trapezoid => {
            let cut = 14.0 * scale;
            let _ = writeln!(
                out,
                r#"<polygon points="{cx1:.2},{y:.2} {x2:.2},{y:.2} {x3:.2},{y2:.2} {x:.2},{y2:.2}" {common}/>"#,
                cx1 = x + cut,
                x2 = x + nw - cut,
                x3 = x + nw,
                y2 = y + nh
            );
        }
        Shape::Asymmetric => {
            let _ = writeln!(
                out,
                r#"<polygon points="{x:.2},{y:.2} {x2:.2},{y:.2} {x2:.2},{y2:.2} {x:.2},{y2:.2} {px:.2},{cy:.2}" {common}/>"#,
                x2 = x + nw,
                y2 = y + nh,
                px = x + nw * 0.72
            );
        }
        Shape::Subroutine => {
            let _ = writeln!(
                out,
                r#"<rect x="{x:.2}" y="{y:.2}" width="{nw:.2}" height="{nh:.2}" rx="2" {common}/>"#
            );
            let _ = writeln!(
                out,
                r#"<line x1="{x1:.2}" y1="{y:.2}" x2="{x1:.2}" y2="{y2:.2}" stroke="{}" stroke-width="0.7"/>"#,
                xml_color(&style.stroke),
                x1 = x + 6.0 * scale,
                y2 = y + nh
            );
            let _ = writeln!(
                out,
                r#"<line x1="{x1:.2}" y1="{y:.2}" x2="{x1:.2}" y2="{y2:.2}" stroke="{}" stroke-width="0.7"/>"#,
                xml_color(&style.stroke),
                x1 = x + nw - 6.0 * scale,
                y2 = y + nh
            );
        }
        Shape::Cylinder => {
            let _ = writeln!(
                out,
                r#"<rect x="{x:.2}" y="{y:.2}" width="{nw:.2}" height="{nh:.2}" rx="5" {common}/>"#
            );
            let _ = writeln!(
                out,
                r#"<line x1="{x:.2}" y1="{ly:.2}" x2="{x2:.2}" y2="{ly:.2}" stroke="{}" stroke-width="0.7"/>"#,
                xml_color(&style.stroke),
                ly = y + nh * 0.18,
                x2 = x + nw
            );
        }
        Shape::Circle | Shape::DoubleCircle => {
            let r = nw.min(nh) / 2.0;
            let _ = writeln!(
                out,
                r#"<ellipse cx="{cx:.2}" cy="{cy:.2}" rx="{r:.2}" ry="{r:.2}" {common}/>"#
            );
            if node.shape == Shape::DoubleCircle {
                let _ = writeln!(
                    out,
                    r#"<ellipse cx="{cx:.2}" cy="{cy:.2}" rx="{r2:.2}" ry="{r2:.2}" fill="none" stroke="{}" stroke-width="0.7"/>"#,
                    xml_color(&style.stroke),
                    r2 = (r - 3.0).max(1.0)
                );
            }
        }
        _ => {
            let rx = match node.shape {
                Shape::Stadium => nh / 2.0,
                Shape::Round => nh / 4.0,
                _ => 3.5,
            };
            let _ = writeln!(
                out,
                r#"<rect x="{x:.2}" y="{y:.2}" width="{nw:.2}" height="{nh:.2}" rx="{rx:.2}" {common}/>"#
            );
        }
    }

    let wrap = if node.shape == Shape::Diamond { 16 } else { 26 };
    let lines = wrapped_lines(&node.label, wrap);
    let line_h = font * 1.35;
    let first = cy - (lines.len().saturating_sub(1) as f32 * line_h) / 2.0 + font * 0.35;
    for (i, line) in lines.iter().enumerate() {
        let _ = writeln!(
            out,
            r#"<text x="{cx:.2}" y="{ly:.2}" text-anchor="middle" font-family="Source Sans Pro, Noto Sans, Noto Sans SC, Microsoft YaHei" font-size="{font:.2}" font-weight="500" fill="{}">{}</text>"#,
            xml_color(&style.text),
            xml_escape(line),
            ly = first + i as f32 * line_h
        );
    }
}

fn emit_svg_route(
    out: &mut String,
    route: &Route,
    nodes: &[LaidNode],
    direction: Direction,
    tx: &impl Fn(f32) -> f32,
    ty: &impl Fn(f32) -> f32,
    font: f32,
    stroke: f32,
) {
    if route.edge.kind == LineKind::Invisible {
        return;
    }
    let (paint, dashed) = match route.edge.kind {
        LineKind::Solid => ("#867d6d", false),
        LineKind::Dotted => ("#867d6d", true),
        LineKind::Thick => ("#4f4a42", false),
        LineKind::Invisible => return,
    };
    let width = if route.edge.kind == LineKind::Thick {
        stroke * 2.0
    } else {
        stroke
    };
    let chain = &route.chain;
    if chain.len() < 2 {
        return;
    }
    let first = &nodes[chain[0]];
    let last = &nodes[*chain.last().unwrap()];
    let vertical = matches!(direction, Direction::TopDown | Direction::BottomUp);
    let forward = if vertical {
        last.y >= first.y
    } else {
        last.x >= first.x
    };
    let dir_sign = if forward { 1.0 } else { -1.0 };
    let boundary = |node: &LaidNode, out: bool| -> (f32, f32) {
        if vertical {
            let y = if out {
                if dir_sign > 0.0 {
                    node.y + node.height / 2.0
                } else {
                    node.y - node.height / 2.0
                }
            } else if dir_sign > 0.0 {
                node.y - node.height / 2.0
            } else {
                node.y + node.height / 2.0
            };
            (node.x, y)
        } else {
            let x = if out {
                if dir_sign > 0.0 {
                    node.x + node.width / 2.0
                } else {
                    node.x - node.width / 2.0
                }
            } else if dir_sign > 0.0 {
                node.x - node.width / 2.0
            } else {
                node.x + node.width / 2.0
            };
            (x, node.y)
        }
    };
    let (sx, sy) = boundary(first, true);
    let (ex, ey) = boundary(last, false);
    let mut points: Vec<(f32, f32)> = Vec::new();
    points.push((sx, sy));
    for &v in &chain[1..chain.len() - 1] {
        points.push((nodes[v].x, nodes[v].y));
    }
    points.push((ex, ey));

    let mut d = format!("M {:.2} {:.2}", tx(sx), ty(sy));
    for pair in points.windows(2) {
        let (x0, y0) = pair[0];
        let (x1, y1) = pair[1];
        let dx = x1 - x0;
        let dy = y1 - y0;
        let (c1, c2) = if vertical {
            let bend = (dy.abs() * 0.5).max(22.0) * dy.signum();
            ((x0, y0 + bend), (x1, y1 - bend))
        } else {
            let bend = (dx.abs() * 0.5).max(22.0) * dx.signum();
            ((x0 + bend, y0), (x1 - bend, y1))
        };
        let _ = write!(
            d,
            " C {:.2} {:.2}, {:.2} {:.2}, {:.2} {:.2}",
            tx(c1.0),
            ty(c1.1),
            tx(c2.0),
            ty(c2.1),
            tx(x1),
            ty(y1)
        );
    }
    let _ = writeln!(
        out,
        r#"<path d="{d}" fill="none" stroke="{paint}" stroke-width="{width:.2}"{dash}/>"#,
        dash = if dashed {
            r#" stroke-dasharray="3 3""#
        } else {
            ""
        }
    );

    let last_before = points[points.len().saturating_sub(2)];
    let angle = (ex - last_before.0).atan2(ey - last_before.1);
    if route.edge.arrow_end {
        let size = (7.0 * stroke).max(4.0);
        let a1 = angle + 2.5;
        let a2 = angle - 2.5;
        let _ = writeln!(
            out,
            r#"<polygon points="{x:.2},{y:.2} {p1x:.2},{p1y:.2} {p2x:.2},{p2y:.2}" fill="{paint}"/>"#,
            x = tx(ex),
            y = ty(ey),
            p1x = tx(ex + a1.cos() * size),
            p1y = ty(ey + a1.sin() * size),
            p2x = tx(ex + a2.cos() * size),
            p2y = ty(ey + a2.sin() * size)
        );
    }

    if !route.edge.label.trim().is_empty() {
        let mid = midpoint(&points);
        let label = clean_label(&route.edge.label);
        let label_w = display_width(&label) as f32 * font * 0.54 + 10.0;
        let lx = tx(mid.0) - label_w / 2.0;
        let ly = ty(mid.1) - font * 0.7 - 2.0;
        let _ = writeln!(
            out,
            r#"<rect x="{lx:.2}" y="{ly:.2}" width="{label_w:.2}" height="{lh:.2}" rx="2" fill='#fcfaf5'/>"#,
            lh = font * 1.6
        );
        let _ = writeln!(
            out,
            r#"<text x="{cx:.2}" y="{cy:.2}" text-anchor="middle" font-family="Source Sans Pro, Noto Sans SC, Microsoft YaHei" font-size="{font:.2}" fill='#6e6659'>{}</text>"#,
            xml_escape(&label),
            cx = tx(mid.0),
            cy = ly + font * 1.2
        );
    }
}

fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

fn xml_color(color: &str) -> String {
    if color.starts_with('#') || color.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ') {
        xml_escape(color)
    } else {
        "#2b2823".to_owned()
    }
}

fn blend_hex(a: &str, b: &str, t: f32) -> String {
    let parse = |s: &str| -> (u8, u8, u8) {
        let s = s.trim().trim_start_matches('#');
        if s.len() >= 6 {
            (
                u8::from_str_radix(&s[0..2], 16).unwrap_or(0),
                u8::from_str_radix(&s[2..4], 16).unwrap_or(0),
                u8::from_str_radix(&s[4..6], 16).unwrap_or(0),
            )
        } else {
            (0, 0, 0)
        }
    };
    let (ar, ag, ab) = parse(a);
    let (br, bg, bb) = parse(b);
    let mix = |x: u8, y: u8| -> u8 {
        ((x as f32) * (1.0 - t) + (y as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    format!("#{:02x}{:02x}{:02x}", mix(ar, br), mix(ag, bg), mix(ab, bb))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_flowchart() {
        let source = "flowchart TD\nA[Start] --> B{Ready?}\nB -->|Yes| C[Ship]\nB -->|No| A\n";
        let parsed = parse(source).unwrap();
        assert_eq!(parsed.nodes.len(), 3);
        assert_eq!(parsed.edges.len(), 3);
        assert_eq!(parsed.nodes[1].shape, Shape::Diamond);
    }

    #[test]
    fn renders_svg() {
        let source = "graph LR\nA([Begin]) --> B[Work] --> C([End])\n";
        let out = render_svg(source, 500.0, 700.0, "#e08a5d").unwrap();
        assert!(out.svg.starts_with("<svg"));
        assert!(out.svg.contains("Begin"));
        assert!(out.width_pt > 0.0 && out.height_pt > 0.0);
    }
}
