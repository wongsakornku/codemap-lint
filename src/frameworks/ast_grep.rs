use ast_grep_core::matcher::PatternBuilder;
use ast_grep_core::tree_sitter::{LanguageExt, StrDoc};
use ast_grep_core::{Language, Pattern, PatternError};

#[derive(Clone)]
pub(super) struct AstGrepLanguage(pub tree_sitter::Language);

impl Language for AstGrepLanguage {
    fn kind_to_id(&self, kind: &str) -> u16 {
        self.0.id_for_node_kind(kind, true)
    }

    fn field_to_id(&self, field: &str) -> Option<u16> {
        self.0.field_id_for_name(field).map(|id| id.get())
    }

    fn build_pattern(&self, builder: &PatternBuilder) -> Result<Pattern, PatternError> {
        builder.build(|source| StrDoc::try_new(source, self.clone()))
    }
}

impl LanguageExt for AstGrepLanguage {
    fn get_ts_language(&self) -> tree_sitter::Language {
        self.0.clone()
    }
}
