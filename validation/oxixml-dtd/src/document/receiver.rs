//! What a pass through a document feeds.

use oxixml_support::pos::TextPosition;

use crate::error::{Error, ValidityErrorKind};
use crate::limits::Budget;
use crate::validate::Validator;

/// What a pass through a document feeds with what it reads, the entities expanded: the validator,
/// or the writer of [`DocumentExpander`](crate::DocumentExpander).
pub(super) trait Receiver {
    /// Tells where in the document what is fed next begins.
    fn set_position(&mut self, position: TextPosition);

    /// Whether the values of `attribute` are to be fed as those of a tokenized type (XML 1.0
    /// §3.3.3), without the spaces that do not separate tokens.
    fn is_tokenized(&self, element: &str, attribute: &str) -> bool;

    /// A start tag. What the receiver adds to it from the DTD is charged to `budget`.
    fn start_element(
        &mut self,
        name: &str,
        attributes: &[(&str, &str)],
        budget: &mut Budget,
    ) -> Result<(), Error>;

    fn end_element(&mut self, name: &str);

    /// Character data written as itself.
    fn characters(&mut self, text: &str);

    /// Character data of a reference or of a CDATA section.
    fn reference_data(&mut self, text: &str);

    /// Something in the content that is no character data. A comment and a processing instruction
    /// are not fed by this method alone.
    fn markup(&mut self);

    /// A comment, by what is between its `<!--` and its `-->`.
    fn comment(&mut self, text: &str) -> Result<(), Error>;

    /// A processing instruction, by what is between its `<?` and its `?>`.
    fn processing_instruction(&mut self, text: &str) -> Result<(), Error>;

    /// The document violates a validity constraint in a reference to an entity. An error ends the
    /// pass.
    fn violation(&mut self, kind: ValidityErrorKind) -> Result<(), Error>;
}

impl Receiver for Validator<'_> {
    fn set_position(&mut self, position: TextPosition) {
        Validator::set_position(self, position);
    }

    /// The validator normalizes the values itself, and has to see the spaces: they matter where
    /// the declaration is external and the document `standalone` (§2.9).
    fn is_tokenized(&self, _element: &str, _attribute: &str) -> bool {
        false
    }

    fn start_element(
        &mut self,
        name: &str,
        attributes: &[(&str, &str)],
        _budget: &mut Budget,
    ) -> Result<(), Error> {
        Validator::start_element(self, name, attributes);
        Ok(())
    }

    fn end_element(&mut self, name: &str) {
        Validator::end_element(self, name);
    }

    fn characters(&mut self, text: &str) {
        Validator::characters(self, text);
    }

    fn reference_data(&mut self, text: &str) {
        Validator::reference_data(self, text);
    }

    fn markup(&mut self) {
        Validator::markup(self);
    }

    fn comment(&mut self, _text: &str) -> Result<(), Error> {
        Validator::markup(self);
        Ok(())
    }

    fn processing_instruction(&mut self, _text: &str) -> Result<(), Error> {
        Validator::markup(self);
        Ok(())
    }

    fn violation(&mut self, kind: ValidityErrorKind) -> Result<(), Error> {
        self.report_error(kind);
        Ok(())
    }
}
