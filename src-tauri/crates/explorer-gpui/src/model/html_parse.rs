//! An HTML document parsed for the preview's layout within a budget
//! (LB:html-preview-r1, review round 2).
//!
//! A file's markup is untrusted, and html5ever's tree builder is not
//! linear in it: every start tag checks the stack of open elements for
//! scope, so 60,000 nested `<div>`s (well inside the 512 KB read limit)
//! take seconds to parse before anything is laid out, and style and
//! layout then recurse down the tree. A hand-written scan of the tags
//! cannot know what the parser will build (stray end tags, `<!-->`,
//! `<noscript>`, HTML breaking out of SVG, foreign elements nesting by
//! names HTML closes), so the parse itself is bounded: [`Guard`] sits
//! between the tree builder and Blitz's sink, follows each node's depth
//! and counts the nodes, and the source is fed in [`CHUNK`]-byte pieces
//! so the parse stops within one piece of the budget being spent.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::Hash;
use std::rc::Rc;

use html5ever::tendril::StrTendril;
use html5ever::tokenizer::TokenizerOpts;
use html5ever::tree_builder::{ElementFlags, NodeOrText, QuirksMode, TreeBuilderOpts, TreeSink};
use html5ever::{Attribute, ParseOpts, QualName};

/// The deepest element nesting built: Blink's HTML parser nests no
/// deeper (`kMaximumHTMLParserDOMTreeDepth`).
pub const MAX_DEPTH: usize = 512;
/// The most nodes (elements, comments) built. 49,000 flat elements lay
/// out in about a second in a debug build, so a page within it stays well
/// inside the helper's deadline; one past it is refused.
pub const MAX_NODES: usize = 100_000;
/// The source fed to the parser between budget checks.
pub const CHUNK: usize = 4096;

/// Why a document was not built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    TooDeep,
    TooManyNodes,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Refused::TooDeep => "nested too deeply to parse",
            Refused::TooManyNodes => "too many elements to lay out",
        })
    }
}

/// The budget a parse spends.
#[derive(Debug, Clone, Copy)]
pub struct Budget {
    pub depth: usize,
    pub nodes: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            depth: MAX_DEPTH,
            nodes: MAX_NODES,
        }
    }
}

/// A tree sink that passes every call to `inner` and keeps the tree it
/// builds within `budget`, noting the first overrun in `refused`.
pub struct Guard<S: TreeSink> {
    inner: S,
    budget: Budget,
    document: S::Handle,
    depths: RefCell<HashMap<S::Handle, usize>>,
    nodes: Cell<usize>,
    refused: Rc<Cell<Option<Refused>>>,
}

impl<S: TreeSink> Guard<S>
where
    S::Handle: Eq + Hash,
{
    pub fn new(inner: S, budget: Budget) -> Self {
        let document = inner.get_document();
        let mut depths = HashMap::new();
        depths.insert(document.clone(), 0);
        Self {
            inner,
            budget,
            document,
            depths: RefCell::new(depths),
            nodes: Cell::new(0),
            refused: Rc::default(),
        }
    }

    /// The first overrun, read while the parser owns the guard.
    pub fn tripwire(&self) -> Rc<Cell<Option<Refused>>> {
        self.refused.clone()
    }

    fn refuse(&self, why: Refused) {
        if self.refused.get().is_none() {
            self.refused.set(Some(why));
        }
    }

    fn depth(&self, handle: &S::Handle) -> usize {
        self.depths.borrow().get(handle).copied().unwrap_or(0)
    }

    /// `node` now sits at `depth`.
    fn place(&self, node: &NodeOrText<S::Handle>, depth: usize) {
        if let NodeOrText::AppendNode(node) = node {
            self.depths.borrow_mut().insert(node.clone(), depth);
            if depth > self.budget.depth {
                self.refuse(Refused::TooDeep);
            }
        }
    }

    fn created(&self, handle: S::Handle) -> S::Handle {
        let nodes = self.nodes.get() + 1;
        self.nodes.set(nodes);
        if nodes > self.budget.nodes {
            self.refuse(Refused::TooManyNodes);
        }
        handle
    }
}

impl<S: TreeSink> TreeSink for Guard<S>
where
    S::Handle: Eq + Hash,
{
    type Handle = S::Handle;
    type Output = (S::Output, Option<Refused>);
    type ElemName<'a>
        = S::ElemName<'a>
    where
        Self: 'a;

    fn finish(self) -> Self::Output {
        let refused = self.refused.get();
        (self.inner.finish(), refused)
    }

    fn parse_error(&self, msg: Cow<'static, str>) {
        self.inner.parse_error(msg)
    }

    fn get_document(&self) -> Self::Handle {
        self.document.clone()
    }

    fn elem_name<'a>(&'a self, target: &'a Self::Handle) -> Self::ElemName<'a> {
        self.inner.elem_name(target)
    }

    fn create_element(
        &self,
        name: QualName,
        attrs: Vec<Attribute>,
        flags: ElementFlags,
    ) -> Self::Handle {
        self.created(self.inner.create_element(name, attrs, flags))
    }

    fn create_comment(&self, text: StrTendril) -> Self::Handle {
        self.created(self.inner.create_comment(text))
    }

    fn create_pi(&self, target: StrTendril, data: StrTendril) -> Self::Handle {
        self.created(self.inner.create_pi(target, data))
    }

    fn append(&self, parent: &Self::Handle, child: NodeOrText<Self::Handle>) {
        self.place(&child, self.depth(parent) + 1);
        self.inner.append(parent, child)
    }

    fn append_based_on_parent_node(
        &self,
        element: &Self::Handle,
        prev_element: &Self::Handle,
        child: NodeOrText<Self::Handle>,
    ) {
        // Beside `element` (in its parent) or in `prev_element`: the deeper.
        let depth = self.depth(element).max(self.depth(prev_element) + 1);
        self.place(&child, depth);
        self.inner
            .append_based_on_parent_node(element, prev_element, child)
    }

    fn append_doctype_to_document(
        &self,
        name: StrTendril,
        public_id: StrTendril,
        system_id: StrTendril,
    ) {
        self.inner
            .append_doctype_to_document(name, public_id, system_id)
    }

    fn mark_script_already_started(&self, node: &Self::Handle) {
        self.inner.mark_script_already_started(node)
    }

    fn pop(&self, node: &Self::Handle) {
        self.inner.pop(node)
    }

    fn get_template_contents(&self, target: &Self::Handle) -> Self::Handle {
        let contents = self.inner.get_template_contents(target);
        let depth = self.depth(target) + 1;
        self.depths.borrow_mut().insert(contents.clone(), depth);
        contents
    }

    fn same_node(&self, x: &Self::Handle, y: &Self::Handle) -> bool {
        self.inner.same_node(x, y)
    }

    fn set_quirks_mode(&self, mode: QuirksMode) {
        self.inner.set_quirks_mode(mode)
    }

    fn append_before_sibling(&self, sibling: &Self::Handle, new_node: NodeOrText<Self::Handle>) {
        self.place(&new_node, self.depth(sibling));
        self.inner.append_before_sibling(sibling, new_node)
    }

    fn add_attrs_if_missing(&self, target: &Self::Handle, attrs: Vec<Attribute>) {
        self.inner.add_attrs_if_missing(target, attrs)
    }

    fn associate_with_form(
        &self,
        target: &Self::Handle,
        form: &Self::Handle,
        nodes: (&Self::Handle, Option<&Self::Handle>),
    ) {
        self.inner.associate_with_form(target, form, nodes)
    }

    fn remove_from_parent(&self, target: &Self::Handle) {
        self.inner.remove_from_parent(target)
    }

    fn reparent_children(&self, node: &Self::Handle, new_parent: &Self::Handle) {
        // The moved children's own depths are not followed (the adoption
        // agency moves few); the laid-out tree is checked again.
        self.inner.reparent_children(node, new_parent)
    }

    fn is_mathml_annotation_xml_integration_point(&self, handle: &Self::Handle) -> bool {
        self.inner
            .is_mathml_annotation_xml_integration_point(handle)
    }

    fn set_current_line(&self, line_number: u64) {
        self.inner.set_current_line(line_number)
    }

    fn allow_declarative_shadow_roots(&self, intended_parent: &Self::Handle) -> bool {
        self.inner.allow_declarative_shadow_roots(intended_parent)
    }

    fn attach_declarative_shadow(
        &self,
        location: &Self::Handle,
        template: &Self::Handle,
        attrs: &[Attribute],
    ) -> bool {
        self.inner
            .attach_declarative_shadow(location, template, attrs)
    }

    fn maybe_clone_an_option_into_selectedcontent(&self, option: &Self::Handle) {
        self.inner
            .maybe_clone_an_option_into_selectedcontent(option)
    }
}

/// Blitz's own parse options (`DocumentHtmlParser::parse_into_mutator`):
/// no scripting, so `<noscript>` content is parsed as markup.
fn options() -> ParseOpts {
    ParseOpts {
        tokenizer: TokenizerOpts::default(),
        tree_builder: TreeBuilderOpts {
            exact_errors: false,
            scripting_enabled: false,
            iframe_srcdoc: false,
            drop_doctype: true,
            quirks_mode: QuirksMode::NoQuirks,
        },
    }
}

/// The pieces of `source` at most [`CHUNK`] bytes each, cut on character
/// boundaries.
fn chunks(source: &str) -> impl Iterator<Item = &str> {
    let mut rest = source;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let mut cut = rest.len().min(CHUNK);
        while !rest.is_char_boundary(cut) {
            cut += 1;
        }
        let (piece, tail) = rest.split_at(cut);
        rest = tail;
        Some(piece)
    })
}

/// Which parser reads a source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Syntax {
    Html,
    Xml,
}

/// Parses `source` into `sink` within `budget`: the sink's output, or why
/// the parse stopped (within one [`CHUNK`] of the overrun).
pub fn parse<S: TreeSink>(
    sink: S,
    source: &str,
    syntax: Syntax,
    budget: Budget,
) -> Result<S::Output, Refused>
where
    S::Handle: Eq + Hash,
{
    let guard = Guard::new(sink, budget);
    let tripwire = guard.tripwire();
    let finished = match syntax {
        Syntax::Html => feed(
            html5ever::parse_document(guard, options()),
            source,
            &tripwire,
        ),
        Syntax::Xml => feed(
            xml5ever::driver::parse_document(guard, Default::default()),
            source,
            &tripwire,
        ),
    };
    match finished.map(|(output, refused)| (output, refused.or(tripwire.get()))) {
        Some((output, None)) => Ok(output),
        Some((_, Some(why))) => Err(why),
        None => Err(tripwire.get().unwrap_or(Refused::TooDeep)),
    }
}

/// `source` fed to `parser` a piece at a time: its output, or nothing once
/// `tripwire` trips.
fn feed<P: html5ever::tendril::TendrilSink<html5ever::tendril::fmt::UTF8>>(
    mut parser: P,
    source: &str,
    tripwire: &Cell<Option<Refused>>,
) -> Option<P::Output> {
    for piece in chunks(source) {
        parser.process(StrTendril::from(piece));
        if tripwire.get().is_some() {
            return None;
        }
    }
    Some(parser.finish())
}

/// `source` laid into a new Blitz document within the default budget, as
/// `HtmlDocument::from_html` would: XHTML (an XML declaration, an XHTML
/// doctype or root) through the XML parser, the rest as HTML.
pub fn document(
    source: &str,
    config: blitz_dom::DocumentConfig,
) -> Result<blitz_dom::BaseDocument, Refused> {
    let syntax = if xhtml(source) {
        Syntax::Xml
    } else {
        Syntax::Html
    };
    let mut doc = blitz_dom::BaseDocument::new(config);
    {
        let mut mutator = doc.mutate();
        let mut sink = blitz_html::DocumentHtmlParser::new(&mut mutator);
        sink.is_xml = syntax == Syntax::Xml;
        parse(sink, source, syntax, Budget::default())?;
    }
    Ok(doc)
}

/// Blitz's sniff for XHTML (`DocumentHtmlParser::parse_into_mutator`).
fn xhtml(source: &str) -> bool {
    let root = || {
        let rest = source.trim_start_matches('\u{feff}').trim_start();
        let Some(rest) = rest.strip_prefix("<html") else {
            return false;
        };
        let Some(end) = rest.find('>') else {
            return false;
        };
        rest[..end].contains("xmlns=\"http://www.w3.org/1999/xhtml\"")
            || rest[..end].contains("xmlns='http://www.w3.org/1999/xhtml'")
    };
    source.starts_with("<?xml")
        || source.starts_with("<!DOCTYPE") && {
            let first = source.lines().next().unwrap_or_default();
            first.contains("XHTML") || first.contains("xhtml")
        }
        || root()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    /// A sink that builds nothing: the guard's own count and depth.
    #[derive(Default)]
    struct Nothing {
        /// Shared, so a test reads how many nodes the parser built before
        /// it was stopped (`parse` consumes the sink).
        next: Rc<Cell<usize>>,
        names: RefCell<HashMap<usize, QualName>>,
    }

    impl TreeSink for Nothing {
        type Handle = usize;
        type Output = ();
        type ElemName<'a> = std::cell::Ref<'a, QualName>;
        fn finish(self) {}
        fn parse_error(&self, _: Cow<'static, str>) {}
        fn get_document(&self) -> usize {
            0
        }
        fn elem_name<'a>(&'a self, target: &'a usize) -> Self::ElemName<'a> {
            std::cell::Ref::map(self.names.borrow(), |n| &n[target])
        }
        fn create_element(&self, name: QualName, _: Vec<Attribute>, _: ElementFlags) -> usize {
            let id = self.next.get() + 1;
            self.next.set(id);
            self.names.borrow_mut().insert(id, name);
            id
        }
        fn create_comment(&self, _: StrTendril) -> usize {
            let id = self.next.get() + 1;
            self.next.set(id);
            id
        }
        fn create_pi(&self, _: StrTendril, _: StrTendril) -> usize {
            self.create_comment(StrTendril::new())
        }
        fn append(&self, _: &usize, _: NodeOrText<usize>) {}
        fn append_based_on_parent_node(&self, _: &usize, _: &usize, _: NodeOrText<usize>) {}
        fn append_doctype_to_document(&self, _: StrTendril, _: StrTendril, _: StrTendril) {}
        fn get_template_contents(&self, target: &usize) -> usize {
            *target
        }
        fn same_node(&self, x: &usize, y: &usize) -> bool {
            x == y
        }
        fn set_quirks_mode(&self, _: QuirksMode) {}
        fn append_before_sibling(&self, _: &usize, _: NodeOrText<usize>) {}
        fn add_attrs_if_missing(&self, _: &usize, _: Vec<Attribute>) {}
        fn remove_from_parent(&self, _: &usize) {}
        fn reparent_children(&self, _: &usize, _: &usize) {}
    }

    fn parsed(source: &str) -> Result<(), Refused> {
        parse(Nothing::default(), source, Syntax::Html, Budget::default())
    }

    /// The result of parsing `source`, and the nodes built before it ended.
    fn parsed_counting(source: &str, syntax: Syntax) -> (Result<(), Refused>, usize) {
        let sink = Nothing::default();
        let built = sink.next.clone();
        let result = parse(sink, source, syntax, Budget::default());
        (result, built.get())
    }

    /// Deep enough, and within the read limit for each payload.
    const N: usize = 40_000;

    /// Each way markup nests deeper than its tags suggest (review round
    /// 2), and the plain one, is refused within a debug build's generous
    /// bound, far inside the helper's 10 s deadline and 20 s CPU limit.
    #[test]
    fn deep_markup_is_refused_while_it_parses() {
        let deep = |open: &str| open.repeat(N);
        let payloads = [
            ("nested divs", deep("<div>")),
            ("stray end tags between", deep("<div></span>")),
            ("abruptly closed comments", deep("<!--><div>")),
            ("one-dash comments", deep("<!---><div>")),
            ("noscript is markup", format!("<noscript>{}", deep("<div>"))),
            (
                "HTML breaking out of SVG",
                format!("<svg>{}", deep("<div/>")),
            ),
            (
                "foreign elements named as HTML's",
                format!("<svg>{}", deep("<tr>")),
            ),
            ("in MathML", format!("<math>{}", deep("<option>"))),
        ];
        for (what, source) in payloads {
            assert!(source.len() <= 512 * 1024, "{what}: within the read limit");
            // Refused while it parses, not after: the parser stops within a
            // few chunks of source, far short of the `N` nodes a full parse
            // builds. Counted in nodes, not seconds, so CPU load cannot
            // fail it.
            let (result, built) = parsed_counting(&source, Syntax::Html);
            assert_eq!(result, Err(Refused::TooDeep), "{what}");
            assert!(built < N / 2, "{what}: {built} nodes built before refusal");
            let into_blitz = document(&source, blitz_dom::DocumentConfig::default());
            assert_eq!(
                into_blitz.err(),
                Some(Refused::TooDeep),
                "{what}: into Blitz"
            );
        }
        // XHTML goes to the XML parser, under the same budget.
        let xml = format!("<?xml version=\"1.0\"?>{}", deep("<a>"));
        let (result, built) = parsed_counting(&xml, Syntax::Xml);
        assert_eq!(result, Err(Refused::TooDeep));
        assert!(built < N / 2, "XHTML: {built} nodes built before refusal");
    }

    #[test]
    fn too_many_nodes_are_refused_and_ordinary_pages_are_not() {
        assert_eq!(
            parsed(&"<i>x</i>".repeat(MAX_NODES + 10)),
            Err(Refused::TooManyNodes)
        );
        assert_eq!(
            parsed(&"<!---->".repeat(MAX_NODES + 10)),
            Err(Refused::TooManyNodes)
        );
        let ordinary = format!(
            "<!doctype html><html><head><style>p{{color:red}}</style></head><body>{}{}</body></html>",
            "<div>".repeat(MAX_DEPTH - 10) + &"</div>".repeat(MAX_DEPTH - 10),
            "<p>Line<li>item<table><tr><td>cell</table>".repeat(500)
        );
        assert_eq!(parsed(&ordinary), Ok(()));
        // Siblings nest nothing, however many end tags are missing from
        // the elements HTML closes for them.
        let siblings =
            "<ul><li>a<li>b</ul><dl><dt>t<dd>d</dl><select><option>a<option>b</select><p>x<p>y";
        assert_eq!(parsed(&siblings.repeat(2000)), Ok(()));
    }

    #[test]
    fn pieces_are_cut_on_character_boundaries() {
        let source = "é".repeat(CHUNK) + "a";
        let pieces: Vec<&str> = chunks(&source).collect();
        assert_eq!(pieces.concat(), source);
        assert!(pieces.iter().all(|p| p.len() <= CHUNK + 3));
        assert_eq!(chunks("").count(), 0);
    }
}
