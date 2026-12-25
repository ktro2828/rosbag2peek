use rospeek_core::{
    CdrDecoder, DefinitionEncoding, FieldType, MessageDefinition, MessageField, MessageSchema,
    SchemaSet, read_stamp,
};

#[test]
fn test_decode_time() {
    let data = [
        0x00, 0x01, 0x00, 0x00, // CDR header
        0xD2, 0x02, 0x00, 0x00, // sec = 722
        0x88, 0x13, 0x00, 0x00, // nanosec = 5000
    ];

    let type_name = String::from("builtin_interfaces/msg/Time");

    let schema = MessageSchema {
        type_name: type_name.clone(),
        fields: vec![
            MessageField {
                name: "sec".into(),
                field_type: FieldType::Object("int32".into()),
            },
            MessageField {
                name: "nanosec".into(),
                field_type: FieldType::Object("uint32".into()),
            },
        ],
    };

    let mut decoder = CdrDecoder::new(&data);
    let result = decoder
        .decode(&schema)
        .unwrap_or_else(|_| panic!("Failed to decode {type_name}"));
    assert_eq!(result["sec"], 722);
    assert_eq!(result["nanosec"], 5000);
}

#[test]
fn test_decode_duration() {
    let data = [
        0x00, 0x01, 0x00, 0x00, // CDR header
        0xD2, 0x02, 0x00, 0x00, // sec = 722
        0x88, 0x13, 0x00, 0x00, // nanosec = 5000
    ];

    let type_name = String::from("builtin_interfaces/msg/Duration");

    let schema = MessageSchema {
        type_name: type_name.clone(),
        fields: vec![
            MessageField {
                name: "sec".into(),
                field_type: FieldType::Object("int32".into()),
            },
            MessageField {
                name: "nanosec".into(),
                field_type: FieldType::Object("uint32".into()),
            },
        ],
    };

    let mut decoder = CdrDecoder::new(&data);
    let result = decoder
        .decode(&schema)
        .unwrap_or_else(|_| panic!("Failed to decode {type_name}"));
    assert_eq!(result["sec"], 722);
    assert_eq!(result["nanosec"], 5000);
}

// #[test]
// fn test_decode_string_array() {
//     let data = [
//         0x00, 0x01, 0x00, 0x00, // CDR header
//         0x02, 0x00, 0x00, 0x00, // array length = 2
//         0x06, 0x00, 0x00, 0x00, // string length = 6
//         b'h', b'e', b'l', b'l', b'o', 0x00, // "hello\\0"
//         0x06, 0x00, 0x00, 0x00, // string length = 6
//         b'w', b'o', b'r', b'l', b'd', 0x00, // "world\\0"
//     ];

//     let type_name = String::from("custom/msg/StringArray");
//     let schema = MessageSchema {
//         type_name: type_name.clone(),
//         fields: vec![MessageField {
//             name: "values".to_string(),
//             field_type: FieldType::Sequence("string".to_string()),
//         }],
//     };

//     let mut decoder = CdrDecoder::new(&data);
//     let result = decoder
//         .decode(&schema)
//         .expect(format!("Failed to decode {type_name}").as_ref());
//     assert_eq!(result["values"][0], "hello");
//     assert_eq!(result["values"][1], "world");
// }

#[test]
fn test_decode_broken_data() {
    let schema = MessageSchema {
        type_name: "foo_msgs/msg/Foo".into(),
        fields: vec![MessageField {
            name: "data".into(),
            field_type: FieldType::Sequence("uint8".into()),
        }],
    };

    for data in [
        &[][..],
        &[0x00, 0x01],
        // the length is larger than the data
        &[0x00, 0x01, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0x01],
    ] {
        assert!(CdrDecoder::new(data).decode(&schema).is_err());
    }
}

#[test]
fn test_decode_compressed_data() {
    let schema = MessageSchema {
        type_name: "foo_msgs/msg/Foo".into(),
        fields: vec![MessageField {
            name: "data".into(),
            field_type: FieldType::Object("uint8".into()),
        }],
    };

    // it can be decoded into a wrong value without an error if the type is simple
    let compressed = [0x28, 0xb5, 0x2f, 0xfd, 0x20, 0x05, 0x29, 0x00];
    let mut decoder = CdrDecoder::new(&compressed);
    let error = decoder.decode(&schema).unwrap_err().to_string();
    assert!(error.contains("`ros2 bag convert`"), "{error}");

    let value = decoder.reset(&[0, 1, 0, 0, 5]).decode(&schema).unwrap();
    assert_eq!(value["data"], 5);
    assert!(decoder.reset(&compressed).decode(&schema).is_err());
}

#[test]
fn test_read_stamp() {
    let little = [0, 1, 0, 0, 2, 0, 0, 0, 5, 0, 0, 0, 0xff];
    assert_eq!(read_stamp(&little), Some(2_000_000_005));
    let big = [0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 5];
    assert_eq!(read_stamp(&big), Some(-1_000_000_000 + 5));
    assert_eq!(read_stamp(&little[..11]), None);
    assert_eq!(read_stamp(&[]), None);

    // compressed by zstd, and nanoseconds of 1 second
    let compressed = [0x28, 0xb5, 0x2f, 0xfd, 2, 0, 0, 0, 5, 0, 0, 0];
    assert_eq!(read_stamp(&compressed), None);
    let mut invalid = little;
    invalid[8..12].copy_from_slice(&1_000_000_000u32.to_le_bytes());
    assert_eq!(read_stamp(&invalid), None);
}

#[test]
fn test_is_stamped() {
    const HEADER: &str = "\n================================================================================\n\
        MSG: std_msgs/Header\nbuiltin_interfaces/Time stamp\nstring frame_id\n";
    for (text, is_stamped) in [
        (
            format!("uint8 A=1\nstd_msgs/Header header\nuint8 x{HEADER}"),
            true,
        ),
        ("builtin_interfaces/Time stamp\nuint8 x".to_string(), true),
        ("builtin_interfaces/Time start\nuint8 x".to_string(), false),
        (format!("uint8 x\nstd_msgs/Header header{HEADER}"), false),
        (format!("std_msgs/Header[] headers{HEADER}"), false),
        ("uint8 x".to_string(), false),
    ] {
        let schemas = SchemaSet::from_definition(&MessageDefinition {
            type_name: "foo_msgs/msg/Foo".to_string(),
            encoding: DefinitionEncoding::Ros2Msg,
            text: text.clone(),
        });
        assert_eq!(schemas.unwrap().is_stamped(), is_stamped, "{text}");
    }
}
