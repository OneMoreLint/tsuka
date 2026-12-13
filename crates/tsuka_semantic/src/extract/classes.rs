use tsrs_ast::{self as ast, Kind, ModifierFlags, Node, NodeFlags};
use tsrs_checker::Type;
use tsrs_core::P;

use super::refs::COLLECTIONS;
use super::{Extractor, key_of_declaration, location, string_literal};
use crate::facts::{Class, Interface, Member, MemberKind, SharedObject, SymbolKey, Variable};

impl Extractor<'_> {
    pub(super) fn class(&mut self, class: P<Node>) {
        let (Some(key), Some(symbol)) = (key_of_declaration(self.root, class), class.symbol()) else {
            return;
        };
        let declared = self.checker.get_declared_type_of_symbol_exported(symbol);
        let mut supertypes = self.checker.get_base_types_exported(declared).to_vec();
        if let Some(clause) = ast::get_heritage_clause(class, Kind::ImplementsKeyword) {
            for &implemented in clause.as_heritage_clause().types().nodes() {
                supertypes.push(self.checker.get_type_from_type_node_exported(implemented));
            }
        }

        let mut members = Vec::new();
        for &member in class.members() {
            let kind = match member.kind() {
                Kind::PropertyDeclaration if !ast::has_syntactic_modifier(member, ModifierFlags::Ambient) => {
                    MemberKind::Field
                }
                Kind::MethodDeclaration => MemberKind::Method,
                Kind::GetAccessor | Kind::SetAccessor => MemberKind::Accessor,
                Kind::Constructor => {
                    for &param in member.parameters() {
                        if ast::is_parameter_property_declaration(param, member) {
                            members.extend(self.member(param, MemberKind::Field, &supertypes));
                        }
                    }
                    continue;
                }
                _ => continue,
            };
            members.extend(self.member(member, kind, &supertypes));
        }

        let error = self.extends_error(declared, 0);
        let extends = self.heritage(class, Kind::ExtendsKeyword).into_iter().next();
        let implements = self.heritage(class, Kind::ImplementsKeyword);
        self.facts.classes.push(Class {
            at: location(self.root, class.name().unwrap_or(class)),
            key,
            is_abstract: ast::has_syntactic_modifier(class, ModifierFlags::Abstract),
            module_level: class.parent().is_some_and(|parent| parent.kind() == Kind::SourceFile),
            extends,
            implements,
            error,
            decorated: ast::has_decorators(class),
            error_names: if error { assigned_names(class) } else { Vec::new() },
            type_params: self.type_params(class),
            members,
        });
    }

    pub(super) fn interface(&mut self, interface: P<Node>) {
        let Some(symbol) = interface.symbol().filter(|symbol| symbol.declarations().len() == 1) else {
            return;
        };
        if interface.flags().contains(NodeFlags::Ambient) {
            return;
        }
        let Some(key) = key_of_declaration(self.root, interface) else {
            return;
        };
        let declared = self.checker.get_declared_type_of_symbol_exported(symbol);
        let supertypes = self.checker.get_base_types_exported(declared).to_vec();
        let mut members = Vec::new();
        let mut callable = false;
        for &member in interface.members() {
            let kind = match member.kind() {
                Kind::PropertySignature => MemberKind::Field,
                Kind::MethodSignature => MemberKind::Method,
                Kind::GetAccessor | Kind::SetAccessor => MemberKind::Accessor,
                _ => {
                    callable = true;
                    continue;
                }
            };
            members.extend(self.member(member, kind, &supertypes));
        }
        let extends = self.heritage(interface, Kind::ExtendsKeyword);
        self.facts.interfaces.push(Interface {
            at: location(self.root, interface.name().unwrap_or(interface)),
            key,
            extends,
            callable,
            type_params: self.type_params(interface),
            members,
        });
    }

    /// The project declarations a class or an interface names in its `extends` or `implements` clause.
    fn heritage(&mut self, declaration: P<Node>, token: Kind) -> Vec<SymbolKey> {
        let Some(clause) = ast::get_heritage_clause(declaration, token) else {
            return Vec::new();
        };
        let mut keys = Vec::new();
        for &named in clause.as_heritage_clause().types().nodes() {
            let Some(name) = (match named.kind() {
                Kind::TypeReference => Some(named.as_type_reference_node().type_name),
                _ => named.expression(),
            }) else {
                continue;
            };
            let declared = self.resolve(name).and_then(|symbol| symbol.declarations().first().copied());
            keys.extend(declared.and_then(|declared| key_of_declaration(self.root, declared)));
        }
        keys
    }

    fn member(&mut self, member: P<Node>, kind: MemberKind, supertypes: &[P<Type>]) -> Option<Member> {
        let name = member.name().filter(|name| name.kind() != Kind::ComputedPropertyName)?;
        let key = key_of_declaration(self.root, member)?;
        let is_private =
            name.kind() == Kind::PrivateIdentifier || ast::has_syntactic_modifier(member, ModifierFlags::Private);
        let text = ast::get_property_name_for_property_name_node(name);
        let inherited =
            supertypes.iter().any(|&supertype| self.checker.get_property_of_type_exported(supertype, &text).is_some());
        let returns_field = match kind {
            MemberKind::Method | MemberKind::Accessor => returns_field(member),
            MemberKind::Field => None,
        };
        Some(Member {
            key,
            at: location(self.root, name),
            kind,
            is_private,
            decorated: ast::has_decorators(member),
            inherited,
            returns_field,
        })
    }

    fn extends_error(&mut self, class: P<Type>, depth: u32) -> bool {
        if depth > 32 {
            return false;
        }
        for base in self.checker.get_base_types_exported(class).to_vec() {
            let Some(symbol) = base.symbol() else {
                continue;
            };
            let from_lib = !symbol.declarations().is_empty()
                && symbol.declarations().iter().all(|&declaration| {
                    ast::get_source_file_of_node(declaration).is_some_and(|file| file.is_declaration_file())
                });
            if symbol.name() == "Error" && from_lib {
                return true;
            }
            let declared = self.checker.get_declared_type_of_symbol_exported(symbol);
            if self.extends_error(declared, depth + 1) {
                return true;
            }
        }
        false
    }

    /// Exported module-level variables that other modules can change: `let` and `var` by assignment, a `const`
    /// object, array or collection through its contents.
    pub(super) fn exported_variables(&mut self, statement: P<Node>) {
        let at_top = statement.parent().is_some_and(|parent| parent.kind() == Kind::SourceFile);
        if !at_top || !ast::has_syntactic_modifier(statement, ModifierFlags::Export) {
            return;
        }
        let list = statement.as_variable_statement().declaration_list.get();
        for &declaration in list.as_variable_declaration_list().declarations.nodes() {
            let Some(name) = declaration.name().filter(|name| name.kind() == Kind::Identifier) else {
                continue;
            };
            let Some(key) = key_of_declaration(self.root, declaration) else {
                continue;
            };
            let at = location(self.root, name);
            if !ast::get_combined_node_flags(declaration).intersects(NodeFlags::Constant) {
                self.facts.mutable_exports.push(Variable { key, at });
                continue;
            }
            let Some(value) = declaration.initializer().map(ast::skip_parentheses) else {
                continue;
            };
            let properties = match value.kind() {
                Kind::ObjectLiteralExpression => value
                    .as_object_literal_expression()
                    .properties
                    .nodes()
                    .iter()
                    .filter(|property| property.kind() == Kind::PropertyAssignment)
                    .filter_map(|&property| key_of_declaration(self.root, property))
                    .collect(),
                Kind::ArrayLiteralExpression => Vec::new(),
                Kind::NewExpression
                    if value.expression().map(ast::skip_parentheses).is_some_and(|class| {
                        class.kind() == Kind::Identifier && COLLECTIONS.contains(&class.text())
                    }) =>
                {
                    Vec::new()
                }
                _ => continue,
            };
            self.facts.shared_objects.push(SharedObject { key, at, properties });
        }
    }
}

/// If `method` is a single `return this.field;` statement, returns `field`.
fn returns_field(method: P<Node>) -> Option<String> {
    let [statement] = method.body()?.statements() else {
        return None;
    };
    (statement.kind() == Kind::ReturnStatement)
        .then(|| statement.expression().map(ast::skip_parentheses).and_then(this_member))
        .flatten()
}

/// The name of the member that `this.name` reads.
fn this_member(node: P<Node>) -> Option<String> {
    (node.kind() == Kind::PropertyAccessExpression
        && node.expression().is_some_and(|object| object.kind() == Kind::ThisKeyword))
    .then(|| node.name().map(|name| name.text().to_string()))
    .flatten()
}

/// String literals that a class assigns to `name`, in a property initializer or in its constructor.
fn assigned_names(class: P<Node>) -> Vec<String> {
    let mut names = Vec::new();
    for &member in class.members() {
        match member.kind() {
            Kind::PropertyDeclaration
                if member.name().is_some_and(|name| {
                    matches!(name.kind(), Kind::Identifier | Kind::StringLiteral) && name.text() == "name"
                }) =>
            {
                names.extend(member.initializer().and_then(string_literal));
            }
            Kind::Constructor => {
                let Some(body) = member.body() else {
                    continue;
                };
                for &statement in body.statements() {
                    if statement.kind() != Kind::ExpressionStatement {
                        continue;
                    }
                    let Some(assignment) = statement.expression() else {
                        continue;
                    };
                    if assignment.kind() != Kind::BinaryExpression {
                        continue;
                    }
                    let data = assignment.as_binary_expression();
                    let target = data.left;
                    if data.operator_token.kind() == Kind::EqualsToken && this_member(target).as_deref() == Some("name")
                    {
                        names.extend(string_literal(data.right.get()));
                    }
                }
            }
            _ => {}
        }
    }
    names
}
