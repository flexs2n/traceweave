//! TypeScript, TSX, and JavaScript syntax extraction (Step 5 T2).

use crate::{header_hash, text, ExtractedFile, ExtractedReference, ExtractedSymbol};
use ccc_domain::{RelationshipType, SymbolKind};
use tree_sitter::Node;

pub(crate) fn walk_ts_js(
    source: &[u8],
    node: Node,
    module_path: &str,
    enclosing: Option<String>,
    out: &mut ExtractedFile,
) {
    let kind = node.kind();

    match kind {
        "function_declaration" | "generator_function_declaration" => {
            if let Some(name_node) = node.child_by_field_name("name") {
                let name = text(source, name_node).to_string();
                let qualified = qualify(module_path, enclosing.as_deref(), &name);
                push_symbol(
                    out,
                    source,
                    node,
                    name,
                    qualified.clone(),
                    SymbolKind::Function,
                );
                walk_children(source, node, module_path, Some(qualified), out);
                return;
            }
        }
        "method_definition" => {
            if let Some(name_node) = node.child_by_field_name("name") {
                let name = text(source, name_node).to_string();
                let qualified = qualify(module_path, enclosing.as_deref(), &name);
                push_symbol(
                    out,
                    source,
                    node,
                    name,
                    qualified.clone(),
                    SymbolKind::Function,
                );
                walk_children(source, node, module_path, Some(qualified), out);
                return;
            }
        }
        "class_declaration" | "abstract_class_declaration" => {
            if let Some(name_node) = node.child_by_field_name("name") {
                let name = text(source, name_node).to_string();
                let qualified = qualify(module_path, enclosing.as_deref(), &name);
                push_symbol(
                    out,
                    source,
                    node,
                    name,
                    qualified.clone(),
                    SymbolKind::Struct,
                );
                record_class_heritage(source, node, &qualified, out);
                walk_children(source, node, module_path, Some(qualified), out);
                return;
            }
        }
        "interface_declaration" => {
            if let Some(name_node) = node.child_by_field_name("name") {
                let name = text(source, name_node).to_string();
                let qualified = qualify(module_path, enclosing.as_deref(), &name);
                push_symbol(
                    out,
                    source,
                    node,
                    name,
                    qualified.clone(),
                    SymbolKind::Trait,
                );
                walk_children(source, node, module_path, Some(qualified), out);
                return;
            }
        }
        "type_alias_declaration" => {
            if let Some(name_node) = node.child_by_field_name("name") {
                let name = text(source, name_node).to_string();
                let qualified = qualify(module_path, enclosing.as_deref(), &name);
                push_symbol(out, source, node, name, qualified, SymbolKind::TypeAlias);
                return;
            }
        }
        "enum_declaration" => {
            if let Some(name_node) = node.child_by_field_name("name") {
                let name = text(source, name_node).to_string();
                let qualified = qualify(module_path, enclosing.as_deref(), &name);
                push_symbol(out, source, node, name, qualified.clone(), SymbolKind::Enum);
                walk_children(source, node, module_path, Some(qualified), out);
                return;
            }
        }
        "variable_declarator" => {
            if let (Some(name_node), Some(value_node)) = (
                node.child_by_field_name("name"),
                node.child_by_field_name("value"),
            ) {
                if name_node.kind() == "identifier"
                    && matches!(
                        value_node.kind(),
                        "arrow_function" | "function_expression" | "function" | "class"
                    )
                {
                    let name = text(source, name_node).to_string();
                    let qualified = qualify(module_path, enclosing.as_deref(), &name);
                    let sym_kind = if value_node.kind() == "class" {
                        SymbolKind::Struct
                    } else {
                        SymbolKind::Function
                    };
                    push_symbol(out, source, node, name, qualified.clone(), sym_kind);
                    walk_ts_js(source, value_node, module_path, Some(qualified), out);
                    return;
                }
            }
        }
        "import_statement" => {
            if let Some(src_node) = node.child_by_field_name("source") {
                let target = text(source, src_node)
                    .trim_matches(|c| c == '\'' || c == '"')
                    .to_string();
                if !target.is_empty() {
                    out.references.push(ExtractedReference {
                        relationship: RelationshipType::Imports,
                        target_name: target,
                        from_qualified: enclosing.clone(),
                        start_line: node.start_position().row as u32 + 1,
                        start_column: node.start_position().column as u32,
                        end_line: node.end_position().row as u32 + 1,
                        end_column: node.end_position().column as u32,
                    });
                }
            }
            return;
        }
        "call_expression" | "new_expression" => {
            let callee = node
                .child_by_field_name("function")
                .or_else(|| node.child_by_field_name("constructor"));
            if let Some(func) = callee {
                let target = call_target(source, func);
                if !target.is_empty() {
                    out.references.push(ExtractedReference {
                        relationship: RelationshipType::Calls,
                        target_name: target,
                        from_qualified: enclosing.clone(),
                        start_line: func.start_position().row as u32 + 1,
                        start_column: func.start_position().column as u32,
                        end_line: func.end_position().row as u32 + 1,
                        end_column: func.end_position().column as u32,
                    });
                }
            }
        }
        _ => {}
    }

    walk_children(source, node, module_path, enclosing, out);
}

fn walk_children(
    source: &[u8],
    node: Node,
    module_path: &str,
    enclosing: Option<String>,
    out: &mut ExtractedFile,
) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk_ts_js(source, child, module_path, enclosing.clone(), out);
    }
}

fn qualify(module_path: &str, enclosing: Option<&str>, name: &str) -> String {
    match enclosing {
        Some(e) => format!("{e}::{name}"),
        None => format!("{module_path}::{name}"),
    }
}

fn push_symbol(
    out: &mut ExtractedFile,
    source: &[u8],
    node: Node,
    name: String,
    qualified_name: String,
    kind: SymbolKind,
) {
    out.symbols.push(ExtractedSymbol {
        name,
        qualified_name,
        kind,
        start_line: node.start_position().row as u32 + 1,
        start_column: node.start_position().column as u32,
        end_line: node.end_position().row as u32 + 1,
        end_column: node.end_position().column as u32,
        signature_hash: header_hash(source, node),
    });
}

fn record_class_heritage(
    source: &[u8],
    class_node: Node,
    class_qualified: &str,
    out: &mut ExtractedFile,
) {
    let mut cursor = class_node.walk();
    for child in class_node.children(&mut cursor) {
        if child.kind() == "class_heritage" {
            let mut hc = child.walk();
            for clause in child.children(&mut hc) {
                if matches!(clause.kind(), "extends_clause" | "implements_clause") {
                    let mut cc = clause.walk();
                    for item in clause.children(&mut cc) {
                        if matches!(
                            item.kind(),
                            "identifier" | "type_identifier" | "generic_type" | "member_expression"
                        ) {
                            let target = text(source, item)
                                .split('<')
                                .next()
                                .unwrap_or("")
                                .trim()
                                .to_string();
                            if !target.is_empty() {
                                out.references.push(ExtractedReference {
                                    relationship: RelationshipType::Implements,
                                    target_name: target,
                                    from_qualified: Some(class_qualified.to_string()),
                                    start_line: item.start_position().row as u32 + 1,
                                    start_column: item.start_position().column as u32,
                                    end_line: item.end_position().row as u32 + 1,
                                    end_column: item.end_position().column as u32,
                                });
                            }
                        }
                    }
                }
            }
        }
    }
}

fn call_target(source: &[u8], node: Node) -> String {
    match node.kind() {
        "identifier" => text(source, node).to_string(),
        "member_expression" => node
            .child_by_field_name("property")
            .map(|p| text(source, p).to_string())
            .unwrap_or_else(|| text(source, node).to_string()),
        _ => String::new(),
    }
}
