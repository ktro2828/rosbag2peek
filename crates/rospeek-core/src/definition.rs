//! Parsers for the message definitions embedded in bag files.
//!
//! Type names of primitives are normalized to the ones of IDL, such as `double` or `boolean`.

use std::collections::HashMap;

use anyhow::{Context, bail, ensure};

use crate::{FieldType, MessageField, MessageSchema, RosPeekResult};

/// Line separating the definitions of a type and its dependencies.
const SEPARATOR_WIDTH: usize = 80;

/// Placeholder member of structures without fields, which occupies one byte in CDR.
const EMPTY_STRUCT_MEMBER: &str = "structure_needs_at_least_one_member";

/// Maximum depth of nested types and modules, which prevents a stack overflow. Types in practice
/// have less than 10 levels.
pub(crate) const MAX_DEPTH: usize = 64;

fn is_separator(line: &str) -> bool {
    let line = line.trim_end();
    line.len() == SEPARATOR_WIDTH && line.bytes().all(|b| b == b'=')
}

/// Returns `true` if the name is a primitive type of IDL, normalized by the parsers.
pub(crate) fn is_primitive(type_name: &str) -> bool {
    matches!(
        type_name,
        "boolean"
            | "octet"
            | "char"
            | "wchar"
            | "float"
            | "double"
            | "int8"
            | "uint8"
            | "int16"
            | "uint16"
            | "int32"
            | "uint32"
            | "int64"
            | "uint64"
            | "string"
            | "wstring"
    )
}

// === ros2msg ===

/// Parses concatenated `.msg` definitions.
///
/// # Arguments
/// * `text` - Definition of `type_name` followed by the ones of its dependencies.
/// * `type_name` - Name of ROS message type, such as `foo_msgs/msg/Foo`.
///
/// # Returns
/// Schemas of `type_name` and its dependencies.
pub fn parse_ros2msg(text: &str, type_name: &str) -> RosPeekResult<Vec<MessageSchema>> {
    let mut schemas = Vec::new();
    let mut current = new_msg_schema(type_name)?;

    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if is_separator(line) {
            let name = lines
                .next()
                .and_then(|l| l.trim().strip_prefix("MSG:"))
                .context("Expected `MSG: <type>` after the separator")?;
            schemas.push(finish_msg_schema(current));
            current = new_msg_schema(name.trim())?;
        } else if let Some(field) = parse_msg_line(line, &current.type_name)
            .with_context(|| format!("Invalid definition of {}: {line}", current.type_name))?
        {
            current.fields.push(field);
        }
    }
    schemas.push(finish_msg_schema(current));

    Ok(schemas)
}

/// Converts a type name into the full form, such as `foo_msgs/Foo` to `foo_msgs/msg/Foo`.
pub(crate) fn normalize_type_name(name: &str) -> RosPeekResult<String> {
    match name.split('/').collect::<Vec<_>>()[..] {
        [package, base] => Ok(format!("{package}/msg/{base}")),
        [_, _, _] => Ok(name.to_string()),
        _ => bail!("Invalid message type name: {name}"),
    }
}

fn new_msg_schema(name: &str) -> RosPeekResult<MessageSchema> {
    Ok(MessageSchema {
        type_name: normalize_type_name(name)?,
        fields: Vec::new(),
    })
}

fn finish_msg_schema(mut schema: MessageSchema) -> MessageSchema {
    if schema.fields.is_empty() {
        schema.fields.push(MessageField {
            name: EMPTY_STRUCT_MEMBER.to_string(),
            field_type: FieldType::Object("uint8".to_string()),
        });
    }
    schema
}

/// Parses a line of `.msg`, and returns `None` if it is blank, a comment or a constant.
fn parse_msg_line(line: &str, parent: &str) -> RosPeekResult<Option<MessageField>> {
    // `#` in a default value is also dropped here, but the type and name always precede it
    let line = line.split('#').next().unwrap_or_default().trim();
    if line.is_empty() {
        return Ok(None);
    }

    let (type_decl, rest) = line
        .split_once(char::is_whitespace)
        .context("Field name is missing")?;
    let rest = rest.trim_start();
    let name_len = rest
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .unwrap_or(rest.len());
    let (name, value) = rest.split_at(name_len);
    ensure!(!name.is_empty(), "Field name is missing");
    if value.trim_start().starts_with('=') {
        return Ok(None); // constant
    }

    Ok(Some(MessageField {
        name: name.to_string(),
        field_type: parse_msg_type(type_decl, parent)?,
    }))
}

/// Parses a type of `.msg`, such as `float64[36]`, `string<=10[<=5]` or `geometry_msgs/Point[]`.
fn parse_msg_type(decl: &str, parent: &str) -> RosPeekResult<FieldType> {
    let (base, array) = match decl.split_once('[') {
        Some((base, array)) => (
            base,
            Some(array.strip_suffix(']').context("`]` is missing")?),
        ),
        None => (decl, None),
    };
    // the upper bound of string does not affect the layout
    let base = base.split_once("<=").map_or(base, |(base, _)| base);

    let type_name = match base {
        "bool" => "boolean".to_string(),
        "byte" => "octet".to_string(),
        "char" => "uint8".to_string(), // `char` of .msg is defined as uint8
        "float32" => "float".to_string(),
        "float64" => "double".to_string(),
        _ if is_primitive(base) => base.to_string(),
        _ => match base.split('/').collect::<Vec<_>>()[..] {
            [name] => {
                let (package, _) = parent.split_once('/').context("Invalid parent type")?;
                format!("{package}/msg/{name}")
            }
            _ => normalize_type_name(base)?,
        },
    };

    Ok(match array {
        None => FieldType::Object(type_name),
        Some("") => FieldType::Sequence(type_name),
        Some(bound) if bound.starts_with("<=") => FieldType::Sequence(type_name),
        Some(length) => FieldType::Array(type_name, length.parse().context("Invalid length")?),
    })
}

// === ros2idl ===

/// Parses `.idl` definitions, which can be concatenated ones.
///
/// # Arguments
/// * `text` - IDL definitions.
///
/// # Returns
/// Schemas of all structures in the definitions.
pub fn parse_ros2idl(text: &str) -> RosPeekResult<Vec<MessageSchema>> {
    // drop separators and the following headers, such as `IDL: foo_msgs/msg/Foo`
    let mut source = String::with_capacity(text.len());
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if is_separator(line) {
            lines.next();
        } else {
            source.push_str(line);
            source.push('\n');
        }
    }

    let mut parser = IdlParser {
        tokens: tokenize_idl(&source)?,
        position: 0,
        modules: Vec::new(),
        typedefs: HashMap::new(),
        schemas: Vec::new(),
    };
    while parser.peek().is_some() {
        parser.parse_definition()?;
    }
    Ok(parser.schemas)
}

/// Splits IDL into tokens. Comments and annotations are dropped, and string literals become `"`.
fn tokenize_idl(source: &str) -> RosPeekResult<Vec<String>> {
    let mut tokens = Vec::new();
    let mut rest = source.trim_start();
    while let Some(c) = rest.chars().next() {
        // preprocessor directives like `#include` are skipped as well as comments
        let length = if rest.starts_with("//") || c == '#' {
            rest.find('\n').unwrap_or(rest.len())
        } else if rest.starts_with("/*") {
            rest.find("*/").context("Unterminated comment in IDL")? + 2
        } else if c == '"' || c == '\'' {
            tokens.push("\"".to_string());
            literal_length(rest, c)?
        } else {
            let length = if rest.starts_with("::") {
                2
            } else {
                match rest.find(|c: char| !c.is_alphanumeric() && c != '_') {
                    Some(0) => c.len_utf8(),
                    Some(length) => length,
                    None => rest.len(),
                }
            };
            tokens.push(rest[..length].to_string());
            length
        };
        rest = rest[length..].trim_start();
    }
    Ok(tokens)
}

/// Returns the length of the quoted literal at the beginning of `source`.
fn literal_length(source: &str, quote: char) -> RosPeekResult<usize> {
    let mut escaped = false;
    for (index, c) in source.char_indices().skip(1) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            _ if c == quote => return Ok(index + 1),
            _ => {}
        }
    }
    bail!("Unterminated literal in IDL")
}

struct IdlParser {
    tokens: Vec<String>,
    position: usize,
    modules: Vec<String>,
    /// Aliased types with their scoped names, such as `foo_msgs/msg/double__36`.
    typedefs: HashMap<String, FieldType>,
    schemas: Vec<MessageSchema>,
}

impl IdlParser {
    fn peek(&self) -> Option<&str> {
        self.tokens.get(self.position).map(String::as_str)
    }

    fn next(&mut self) -> RosPeekResult<String> {
        let token = self
            .tokens
            .get(self.position)
            .context("Unexpected end of IDL")?;
        self.position += 1;
        Ok(token.clone())
    }

    fn accept(&mut self, token: &str) -> bool {
        let accepted = self.peek() == Some(token);
        if accepted {
            self.position += 1;
        }
        accepted
    }

    fn expect(&mut self, expected: &str) -> RosPeekResult<()> {
        let token = self.next()?;
        ensure!(
            token == expected,
            "Expected `{expected}` in IDL, but got `{token}`"
        );
        Ok(())
    }

    fn scoped(&self, name: &str) -> String {
        let mut path = self.modules.clone();
        path.push(name.to_string());
        path.join("/")
    }

    fn parse_definition(&mut self) -> RosPeekResult<()> {
        self.skip_annotations()?;
        match self.next()?.as_str() {
            "module" => {
                ensure!(
                    self.modules.len() < MAX_DEPTH,
                    "Modules nested deeper than {MAX_DEPTH} levels are not supported"
                );
                let name = self.next()?;
                self.modules.push(name);
                self.expect("{")?;
                while !self.accept("}") {
                    self.parse_definition()?;
                }
                self.modules.pop();
            }
            "struct" => {
                let name = self.next()?;
                self.expect("{")?;
                let mut fields = Vec::new();
                while !self.accept("}") {
                    self.parse_members(&mut fields)?;
                }
                self.schemas.push(MessageSchema {
                    type_name: self.scoped(&name),
                    fields,
                });
            }
            "typedef" => {
                let base = self.parse_type()?;
                let (name, alias) = self.parse_declarator(base)?;
                self.typedefs.insert(self.scoped(&name), alias);
            }
            "const" => {
                while self.peek().is_some_and(|t| t != ";") {
                    self.position += 1;
                }
            }
            token => bail!("Unsupported definition in IDL: `{token}`"),
        }
        self.expect(";")
    }

    /// Skips annotations, such as `@key` or `@verbatim (language="comment", text="...")`.
    fn skip_annotations(&mut self) -> RosPeekResult<()> {
        while self.accept("@") {
            self.next()?;
            if self.accept("(") {
                let mut depth = 1;
                while depth > 0 {
                    match self.next()?.as_str() {
                        "(" => depth += 1,
                        ")" => depth -= 1,
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    }

    /// Parses members sharing a type, such as `double x, y;`.
    fn parse_members(&mut self, fields: &mut Vec<MessageField>) -> RosPeekResult<()> {
        self.skip_annotations()?;
        let base = self.parse_type()?;
        loop {
            let (name, field_type) = self.parse_declarator(base.clone())?;
            fields.push(MessageField { name, field_type });
            if !self.accept(",") {
                return self.expect(";");
            }
        }
    }

    /// Parses a name with an optional array length, such as `values[3]`.
    fn parse_declarator(&mut self, base: FieldType) -> RosPeekResult<(String, FieldType)> {
        let name = self.next()?;
        if !self.accept("[") {
            return Ok((name, base));
        }
        let length = self.next()?;
        let length = length
            .parse()
            .with_context(|| format!("Invalid array length in IDL: `{length}`"))?;
        self.expect("]")?;
        match base {
            FieldType::Object(type_name) if self.peek() != Some("[") => {
                Ok((name, FieldType::Array(type_name, length)))
            }
            _ => bail!("Nested array in IDL is not supported: `{name}`"),
        }
    }

    fn parse_type(&mut self) -> RosPeekResult<FieldType> {
        let token = self.next()?;
        let type_name = match token.as_str() {
            "sequence" => {
                self.expect("<")?;
                // checked before parsing the element, because it can be nested any number of times
                if self.peek() == Some("sequence") {
                    bail!("Nested sequence in IDL is not supported");
                }
                let FieldType::Object(type_name) = self.parse_type()? else {
                    bail!("Nested sequence in IDL is not supported");
                };
                if self.accept(",") {
                    self.next()?; // the upper bound does not affect the layout
                }
                self.expect(">")?;
                return Ok(FieldType::Sequence(type_name));
            }
            "string" | "wstring" => {
                if self.accept("<") {
                    self.next()?;
                    self.expect(">")?;
                }
                token.as_str()
            }
            "short" => "int16",
            "long" if self.accept("long") => "int64",
            "long" if self.peek() == Some("double") => bail!("`long double` is not supported"),
            "long" => "int32",
            "unsigned" => match self.next()?.as_str() {
                "short" => "uint16",
                "long" if self.accept("long") => "uint64",
                "long" => "uint32",
                token => bail!("Invalid type in IDL: `unsigned {token}`"),
            },
            token if is_primitive(token) => token,
            _ => return self.parse_scoped_name(token),
        };
        Ok(FieldType::Object(type_name.to_string()))
    }

    fn parse_scoped_name(&mut self, first: String) -> RosPeekResult<FieldType> {
        let mut path = if first == "::" { self.next()? } else { first };
        while self.accept("::") {
            path.push('/');
            path.push_str(&self.next()?);
        }
        let name = if path.contains('/') {
            path
        } else {
            self.scoped(&path)
        };
        Ok(self
            .typedefs
            .get(&name)
            .cloned()
            .unwrap_or(FieldType::Object(name)))
    }
}
