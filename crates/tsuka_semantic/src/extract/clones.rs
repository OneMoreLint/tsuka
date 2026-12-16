use std::hash::{DefaultHasher, Hash, Hasher};

use tsrs_ast::{self as ast, Kind, ModifierFlags, Node, Symbol, SymbolFlags};
use tsrs_core::P;

use super::{Extractor, source_text};
use crate::facts::BodyShape;

/// Symbols that a function body declares and that renaming leaves the same.
const LOCALS: SymbolFlags = SymbolFlags::Variable.union(SymbolFlags::Function).union(SymbolFlags::Class);

/// Must match `semantic-clone`'s thresholds so smaller bodies skip symbol resolution and hashing.
const MIN_BODY_SIZE: u32 = 40;
const MIN_METHOD_BODY_SIZE: u32 = 45;

// korsai-ignore[impl-away-from-type]: this module adds the extractor's methods for one topic
impl Extractor<'_> {
    /// Hashes a function's parameters and body. An expression body counts as a block that returns it, so an arrow
    /// function and a function declaration with the same logic match. Type guards (`x is Foo`) also hash their
    /// predicate target type so two branded guards with identical runtime checks never collide.
    pub(super) fn body_shape(&mut self, declaration: P<Node>, function: P<Node>) {
        if !self.is_production() {
            return;
        }
        let Some(body) = function.body() else {
            return;
        };
        let is_method = declaration.kind() == Kind::MethodDeclaration;
        let min_size = if is_method { MIN_METHOD_BODY_SIZE } else { MIN_BODY_SIZE };
        let predicate_target = function
            .type_node()
            .filter(|node| node.kind() == Kind::TypePredicate)
            .and_then(|node| node.as_type_predicate_node().type_());
        let mut count = 0u32;
        for &param in function.parameters() {
            count_nodes_capped(param, min_size, &mut count);
            if count >= min_size {
                break;
            }
        }
        if count < min_size
            && let Some(target) = predicate_target
        {
            count_nodes_capped(target, min_size, &mut count);
        }
        if count < min_size {
            count_nodes_capped(body, min_size, &mut count);
        }
        if count < min_size {
            return;
        }
        let Some(key) = self.decl_key(declaration) else {
            return;
        };
        let mut shape = Shape { function, hasher: DefaultHasher::new(), size: 0, locals: Vec::new() };
        for &param in function.parameters() {
            self.hash(&mut shape, param);
        }
        if let Some(return_type) = function.type_node()
            && return_type.kind() == Kind::TypePredicate
        {
            Kind::TypePredicate.hash(&mut shape.hasher);
            if let Some(target) = predicate_target {
                self.hash(&mut shape, target);
            }
        }
        if body.kind() == Kind::Block {
            self.hash(&mut shape, body);
        } else {
            Kind::Block.hash(&mut shape.hasher);
            Kind::ReturnStatement.hash(&mut shape.hasher);
            self.hash(&mut shape, body);
        }
        let exported = !is_method
            && (ast::has_syntactic_modifier(declaration, ModifierFlags::Export)
                || declaration.parent().and_then(|list| list.parent()).is_some_and(|stmt| {
                    stmt.kind() == Kind::VariableStatement && ast::has_syntactic_modifier(stmt, ModifierFlags::Export)
                }));
        self.facts.bodies.push(BodyShape {
            key,
            at: self.loc(declaration.name().unwrap_or(declaration)),
            hash: shape.hasher.finish(),
            size: shape.size,
            is_method,
            exported,
        });
    }

    fn hash(&mut self, shape: &mut Shape, node: P<Node>) {
        shape.size += 1;
        node.kind().hash(&mut shape.hasher);
        match node.kind() {
            Kind::Identifier | Kind::PrivateIdentifier => self.hash_name(shape, node),
            Kind::PrefixUnaryExpression => node.as_prefix_unary_expression().operator.hash(&mut shape.hasher),
            Kind::PostfixUnaryExpression => node.as_postfix_unary_expression().operator.hash(&mut shape.hasher),
            Kind::StringLiteral
            | Kind::NoSubstitutionTemplateLiteral
            | Kind::NumericLiteral
            | Kind::BigIntLiteral
            | Kind::RegularExpressionLiteral
            | Kind::TemplateHead
            | Kind::TemplateMiddle
            | Kind::TemplateTail => source_text(node).hash(&mut shape.hasher),
            _ => {}
        }
        node.for_each_child(&mut |child| {
            self.hash(shape, child);
            false
        });
        // Delimit child lists so `f(g(a), b)` and `f(g(a, b))` do not produce the same stream.
        0u8.hash(&mut shape.hasher);
    }

    /// A local is hashed by the order it first appears in, a project declaration outside the function by its
    /// key, and anything else, such as a property of an object literal or a lib global, by its text.
    fn hash_name(&mut self, shape: &mut Shape, name: P<Node>) {
        if let Some(symbol) = self.resolve(name)
            && let Some(&declaration) = symbol.declarations().first()
        {
            let declared_inside = ast::is_node_descendant_of(declaration, shape.function);
            if declared_inside && symbol.flags().intersects(LOCALS) {
                let index = match shape.locals.iter().position(|&local| local == symbol) {
                    Some(index) => index,
                    None => {
                        shape.locals.push(symbol);
                        shape.locals.len() - 1
                    }
                };
                index.hash(&mut shape.hasher);
                return;
            }
            if !declared_inside && let Some(key) = self.decl_key(declaration) {
                key.hash(&mut shape.hasher);
                return;
            }
        }
        name.text().hash(&mut shape.hasher);
    }
}

fn count_nodes_capped(node: P<Node>, limit: u32, count: &mut u32) {
    if *count >= limit {
        return;
    }
    *count += 1;
    if *count >= limit {
        return;
    }
    node.for_each_child(&mut |child| {
        count_nodes_capped(child, limit, count);
        *count >= limit
    });
}

struct Shape {
    function: P<Node>,
    hasher: DefaultHasher,
    size: u32,
    locals: Vec<P<Symbol>>,
}
