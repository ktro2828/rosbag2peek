use rospeek_core::{
    CdrDecoder, DefinitionEncoding, FieldType, MessageDefinition, SchemaSet, parse_ros2idl,
    parse_ros2msg,
};
use serde_json::json;

const SEPARATOR: &str =
    "================================================================================";

fn schema_set(encoding: DefinitionEncoding, text: String) -> anyhow::Result<SchemaSet> {
    SchemaSet::from_definition(&MessageDefinition {
        type_name: "foo_msgs/msg/Foo".to_string(),
        encoding,
        text,
    })
}

/// Returns fields as pairs of the name and type in debug format.
fn fields(schema: &rospeek_core::MessageSchema) -> Vec<(&str, String)> {
    schema
        .fields
        .iter()
        .map(|f| {
            let field_type = match &f.field_type {
                FieldType::Object(t) => t.clone(),
                FieldType::Sequence(t) => format!("{t}[]"),
                FieldType::Array(t, n) => format!("{t}[{n}]"),
            };
            (f.name.as_str(), field_type)
        })
        .collect()
}

#[test]
fn test_parse_ros2msg() {
    let text = r##"# comment
uint8 CONST=1
string NAME = "a#b"
bool flag true  # trailing comment
byte raw
char c
float64[36] covariance
string<=10[<=5] names ["a=b", "#"]
string text "x = y"
Bar[] bars
geometry_msgs/Point point
std_msgs/msg/Header header
"##;
    let schemas = parse_ros2msg(text, "foo_msgs/msg/Foo").unwrap();

    assert_eq!(schemas.len(), 1);
    assert_eq!(
        fields(&schemas[0]),
        [
            ("flag", "boolean"),
            ("raw", "octet"),
            ("c", "uint8"),
            ("covariance", "double[36]"),
            ("names", "string[]"),
            ("text", "string"),
            ("bars", "foo_msgs/msg/Bar[]"),
            ("point", "geometry_msgs/msg/Point"),
            ("header", "std_msgs/msg/Header"),
        ]
        .map(|(name, t)| (name, t.to_string()))
    );
}

#[test]
fn test_parse_ros2idl() {
    let text = format!(
        r#"{SEPARATOR}
IDL: foo_msgs/msg/Foo
// comment;
/* block
# comment */
#include "foo_msgs/msg/Bar.idl"
module foo_msgs {{
  module msg {{
    typedef double double__3[3];
    typedef foo_msgs::msg::Bar foo_msgs__msg__Bar__2[2];
    module Foo_Constants {{
      const string NAME = "a;}}";
    }};
    @verbatim (language="comment", text=
      "uint8 fake;" "\n" "(\"quoted\")")
    struct Foo {{
      double__3 xyz;
      @default (value="double x;")
      string<10> name;
      sequence<foo_msgs::msg::Bar, 5> bounded;
      sequence<octet> data;
      foo_msgs__msg__Bar__2 bars;
      unsigned long long stamp;
      long a, b;
    }};
  }};
}};

{SEPARATOR}
IDL: foo_msgs/msg/Bar
module foo_msgs {{ module msg {{ struct Bar {{ float x; }}; }}; }};
"#
    );
    let schemas = parse_ros2idl(&text).unwrap();

    assert_eq!(schemas.len(), 2);
    assert_eq!(schemas[0].type_name, "foo_msgs/msg/Foo");
    assert_eq!(schemas[1].type_name, "foo_msgs/msg/Bar");
    assert_eq!(
        fields(&schemas[0]),
        [
            ("xyz", "double[3]"),
            ("name", "string"),
            ("bounded", "foo_msgs/msg/Bar[]"),
            ("data", "octet[]"),
            ("bars", "foo_msgs/msg/Bar[2]"),
            ("stamp", "uint64"),
            ("a", "int32"),
            ("b", "int32"),
        ]
        .map(|(name, t)| (name, t.to_string()))
    );
}

#[test]
fn test_decode_nested_and_empty() {
    let text = format!(
        "Bar[] bars\nEmpty empty\nuint8 last\n\n{SEPARATOR}\nMSG: foo_msgs/Bar\nuint16 x\n\n\
         {SEPARATOR}\nMSG: foo_msgs/Empty\n# no fields\n"
    );
    let schemas = schema_set(DefinitionEncoding::Ros2Msg, text).unwrap();

    let data = [
        0x00, 0x01, 0x00, 0x00, // CDR header
        0x02, 0x00, 0x00, 0x00, // sequence length = 2
        0x01, 0x00, 0x02, 0x00, // x = 1, 2
        0x00, // placeholder of the empty message
        0x07, // last = 7
    ];
    let mut decoder = CdrDecoder::from_schemas(&schemas);
    let value = decoder.reset(&data).decode(schemas.root()).unwrap();

    assert_eq!(value["bars"], json!([{"x": 1}, {"x": 2}]));
    assert_eq!(value["last"], 7);
}

#[test]
fn test_invalid_definitions() {
    for (encoding, text) in [
        // missing dependency
        (DefinitionEncoding::Ros2Msg, "Bar bar"),
        // missing field name
        (DefinitionEncoding::Ros2Msg, "uint8"),
        // missing root
        (
            DefinitionEncoding::Ros2Idl,
            "module foo_msgs { module msg { struct Bar { float x; }; }; };",
        ),
        // unterminated structure
        (
            DefinitionEncoding::Ros2Idl,
            "module foo_msgs { module msg { struct Foo { float x;",
        ),
    ] {
        assert!(
            schema_set(encoding, text.to_string()).is_err(),
            "must be error: {text}"
        );
    }
}

#[test]
fn test_omitted_builtin_interfaces() {
    let text = "builtin_interfaces/Time stamp\nbuiltin_interfaces/Duration[] lifetimes";
    let schemas = schema_set(DefinitionEncoding::Ros2Msg, text.to_string()).unwrap();

    let data = [
        0x00, 0x01, 0x00, 0x00, // CDR header
        0x01, 0x00, 0x00, 0x00, // sec = 1
        0x02, 0x00, 0x00, 0x00, // nanosec = 2
        0x00, 0x00, 0x00, 0x00, // sequence length = 0
    ];
    let mut decoder = CdrDecoder::from_schemas(&schemas);
    let value = decoder.reset(&data).decode(schemas.root()).unwrap();

    assert_eq!(value["stamp"], json!({"sec": 1, "nanosec": 2}));
}

#[test]
fn test_short_type_name() {
    let schemas = SchemaSet::from_definition(&MessageDefinition {
        type_name: "foo_msgs/Foo".to_string(),
        encoding: DefinitionEncoding::Ros2Msg,
        text: "uint8 x".to_string(),
    })
    .unwrap();

    assert_eq!(schemas.root().type_name, "foo_msgs/msg/Foo");
}
