//! [`StyleScope`] for an object of a finished [`FoTree`].

use crate::fo::FoElement;
use crate::property::resolve::{RefineOptions, refine_element};
use crate::property::scope::StyleScope;
use crate::property::shorthand::expansion_targets;
use crate::property::value::Value;
use crate::property::{PropertyId, PropertyKey};
use crate::tree::{FoTree, NodeId, ResolvedProperties};

/// The surroundings of `id` inside `tree`, whose ancestors and preceding
/// siblings are already refined.
pub(crate) struct TreeScope<'a> {
    tree: &'a FoTree,
    id: NodeId,
    element: FoElement,
    options: &'a RefineOptions,
}

impl<'a> TreeScope<'a> {
    pub(crate) fn new(
        tree: &'a FoTree,
        id: NodeId,
        element: FoElement,
        options: &'a RefineOptions,
    ) -> Self {
        Self {
            tree,
            id,
            element,
            options,
        }
    }
}

/// The surroundings a cell's own `column-number` and `number-columns-spanned`
/// are evaluated in. It offers no table column, because which one governs the
/// cell is what these two properties decide.
struct CellPosition<'a>(&'a TreeScope<'a>);

impl StyleScope for CellPosition<'_> {
    fn parent(&self) -> Option<&ResolvedProperties> {
        self.0.parent()
    }

    fn specifying_ancestor(&self, property: PropertyId) -> Option<&ResolvedProperties> {
        self.0.specifying_ancestor(property)
    }

    fn implied_column_number(&self) -> i64 {
        self.0.implied_column_number()
    }
}

impl StyleScope for TreeScope<'_> {
    fn parent(&self) -> Option<&ResolvedProperties> {
        self.tree.parent(self.id).map(|id| self.tree.properties(id))
    }

    fn specifying_ancestor(&self, property: PropertyId) -> Option<&ResolvedProperties> {
        // §5.10.4 speaks of an assignment of the property; a shorthand is
        // interpreted as one of each property it expands into (§5.2).
        let assigns =
            |key: &PropertyKey| key.id == property || expansion_targets(key.id).contains(&property);
        self.tree
            .ancestors(self.id)
            .filter(|ancestor| {
                let specified = &self.tree.node(*ancestor).specified;
                specified.iter().any(|(key, _)| assigns(key))
            })
            .map(|ancestor| self.tree.properties(ancestor))
            .find(|properties| properties.get(property).is_some())
    }

    fn list_block(&self) -> Option<&ResolvedProperties> {
        self.tree
            .nearest_ancestor(self.id, &[FoElement::ListBlock])
            .map(|id| self.tree.properties(id))
    }

    fn region(&self) -> Option<&ResolvedProperties> {
        self.region_in_force().map(|id| self.tree.properties(id))
    }

    fn table_column(&self) -> Option<&ResolvedProperties> {
        self.table_column_in_force()
            .map(|id| self.tree.properties(id))
    }

    fn merged(&self, property: PropertyId) -> Option<&Value> {
        let parent = self.tree.parent(self.id)?;
        if self.tree.element(parent) != Some(FoElement::MultiProperties) {
            return None;
        }
        self.tree
            .children(parent)
            .iter()
            .filter(|sibling| {
                self.tree.element(**sibling) == Some(FoElement::MultiPropertySet)
                    && self.tree.node(**sibling).specifies(property)
            })
            .filter_map(|sibling| self.tree.properties(*sibling).get(property))
            .next_back()
    }

    /// §7.28.8: one more than the last column the preceding sibling covers, or
    /// 1 when there is none or a new row starts.
    fn implied_column_number(&self) -> i64 {
        let Some(previous) = self.preceding_sibling() else {
            return 1;
        };
        // §7.28.11 and §7.28.15: cells directly inside a table-body are
        // divided into rows by these two properties.
        if self.element == FoElement::TableCell
            && self
                .tree
                .parent(self.id)
                .and_then(|id| self.tree.element(id))
                != Some(FoElement::TableRow)
        {
            let starts_row = self
                .tree
                .node(self.id)
                .specified
                .iter()
                .any(|(key, raw)| key.id == PropertyId::StartsRow && raw.trim() == "true");
            let ends_row = self
                .tree
                .properties(previous)
                .value(PropertyId::EndsRow)
                .is_keyword("true");
            if starts_row || ends_row {
                return 1;
            }
        }
        let properties = self.tree.properties(previous);
        let columns = Columns::of(properties);
        columns.number.saturating_add(columns.count())
    }
}

/// The columns an `fo:table-column` describes or an `fo:table-cell` covers.
struct Columns {
    number: i64,
    span: i64,
    repeated: i64,
}

impl Columns {
    fn of(properties: &ResolvedProperties) -> Self {
        let positive = |property| positive(properties.value(property));
        Self {
            number: positive(PropertyId::ColumnNumber),
            span: positive(PropertyId::NumberColumnsSpanned),
            repeated: positive(PropertyId::NumberColumnsRepeated),
        }
    }

    fn count(&self) -> i64 {
        self.span.saturating_mul(self.repeated)
    }

    /// Whether one of the repetitions starts at column `number`.
    fn has(&self, number: i64, span: i64) -> bool {
        let offset = number - self.number;
        self.span == span && offset >= 0 && offset < self.count() && offset % self.span == 0
    }
}

/// §7.28: "If a non-positive or non-integer value is provided, the value will
/// be rounded to the nearest integer value greater than or equal to 1."
fn positive(value: &Value) -> i64 {
    value
        .as_number()
        .map_or(1, |number| (number.round() as i64).max(1))
}

impl TreeScope<'_> {
    /// The nearest preceding sibling of the same kind.
    fn preceding_sibling(&self) -> Option<NodeId> {
        let parent = self.tree.parent(self.id)?;
        self.tree
            .children(parent)
            .iter()
            .copied()
            .take_while(|sibling| *sibling != self.id)
            .filter(|sibling| self.tree.element(*sibling) == Some(self.element))
            .last()
    }

    /// The columns the cell this scope belongs to covers. Its properties are
    /// not refined yet, so the two that matter here are refined separately.
    fn own_columns(&self) -> Columns {
        let specified: Vec<(PropertyKey, String)> = self
            .tree
            .node(self.id)
            .specified
            .iter()
            .filter(|(key, _)| {
                matches!(
                    key.id,
                    PropertyId::ColumnNumber | PropertyId::NumberColumnsSpanned
                )
            })
            .cloned()
            .collect();
        let scope = CellPosition(self);
        // An invalid value is reported when the property itself is refined.
        let refined = refine_element(self.element, &specified, &scope, self.options, &mut |_| {
            Ok(())
        });
        Columns::of(&refined.unwrap_or_default())
    }

    /// The region definition that generated the region reference area this
    /// object's areas end up in, for `from-page-master-region()`.
    fn region_in_force(&self) -> Option<NodeId> {
        let flow = self
            .tree
            .nearest_ancestor(self.id, &[FoElement::Flow, FoElement::StaticContent])
            .or(
                if matches!(self.element, FoElement::Flow | FoElement::StaticContent) {
                    Some(self.id)
                } else {
                    None
                },
            )?;
        let flow_name = self
            .tree
            .properties(flow)
            .get(PropertyId::FlowName)
            .and_then(|value| value.as_str())
            .map(str::to_owned)?;
        let sequence = self
            .tree
            .nearest_ancestor(self.id, &[FoElement::PageSequence])?;
        let master_reference = self
            .tree
            .properties(sequence)
            .get(PropertyId::MasterReference)
            .and_then(|value| value.as_str())
            .map(str::to_owned)?;
        let masters = self.layout_master_set()?;
        let page_master = self.resolve_page_master(masters, &master_reference)?;
        self.tree.children(page_master).iter().copied().find(|id| {
            self.tree
                .properties(*id)
                .get(PropertyId::RegionName)
                .and_then(|value| value.as_str())
                == Some(flow_name.as_str())
        })
    }

    fn layout_master_set(&self) -> Option<NodeId> {
        let root = self.tree.root();
        self.tree
            .children(root)
            .iter()
            .copied()
            .find(|id| self.tree.element(*id) == Some(FoElement::LayoutMasterSet))
    }

    fn master_named(&self, masters: NodeId, name: &str) -> Option<NodeId> {
        self.tree.children(masters).iter().copied().find(|id| {
            self.tree
                .properties(*id)
                .get(PropertyId::MasterName)
                .and_then(|value| value.as_str())
                == Some(name)
        })
    }

    /// Follows a `master-reference` to a `fo:simple-page-master`, stepping
    /// through an `fo:page-sequence-master` when necessary.
    fn resolve_page_master(&self, masters: NodeId, name: &str) -> Option<NodeId> {
        let master = self.master_named(masters, name)?;
        match self.tree.element(master) {
            Some(FoElement::SimplePageMaster) => Some(master),
            Some(FoElement::PageSequenceMaster) => {
                let reference = self.tree.children(master).iter().copied().find_map(|id| {
                    self.tree
                        .properties(id)
                        .get(PropertyId::MasterReference)
                        .and_then(|value| value.as_str())
                        .map(str::to_owned)
                        .or_else(|| {
                            self.tree.children(id).iter().copied().find_map(|nested| {
                                self.tree
                                    .properties(nested)
                                    .get(PropertyId::MasterReference)
                                    .and_then(|value| value.as_str())
                                    .map(str::to_owned)
                            })
                        })
                })?;
                let target = self.master_named(masters, &reference)?;
                if self.tree.element(target) == Some(FoElement::SimplePageMaster) {
                    Some(target)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// The `fo:table-column` that governs this cell, for `from-table-column()`.
    fn table_column_in_force(&self) -> Option<NodeId> {
        let (cell, covered) = if self.element == FoElement::TableCell {
            (self.id, self.own_columns())
        } else {
            let cell = self
                .tree
                .nearest_ancestor(self.id, &[FoElement::TableCell])?;
            (cell, Columns::of(self.tree.properties(cell)))
        };
        let table = self.tree.nearest_ancestor(cell, &[FoElement::Table])?;
        let matching = |span: i64| {
            self.tree.children(table).iter().copied().find(|id| {
                self.tree.element(*id) == Some(FoElement::TableColumn)
                    && Columns::of(self.tree.properties(*id)).has(covered.number, span)
            })
        };
        matching(covered.span).or_else(|| matching(1))
    }
}
