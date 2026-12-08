//! What `{:?}` prints for a tree builder is the same text for the same input every time, whatever
//! key the set of attribute names it keeps for an element with many attributes is hashed under.

use oxixml_infoset::{ExpandedName, TreeBuilder, XdmError};

#[test]
fn a_tree_builder_prints_the_same_while_it_builds_an_element_with_many_attributes() {
    let render = || -> Result<String, XdmError> {
        let mut builder = TreeBuilder::new();
        builder.start_element(ExpandedName::new(None::<&str>, "e"))?;
        for i in 0..100 {
            builder.attribute(ExpandedName::new(None::<&str>, format!("n{i}")), "v")?;
        }
        Ok(format!("{builder:?}"))
    };
    let first = render().map_err(|error| error.to_string());
    assert!(first.is_ok(), "{first:?}");
    assert_eq!(first, render().map_err(|error| error.to_string()));
}
