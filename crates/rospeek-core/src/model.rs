#[derive(Debug, Clone)]
pub struct Topic {
    pub id: u16,
    pub name: String,
    pub type_name: String,
    pub count: u64,
    pub serialization_format: String,
    pub offered_qos_profiles: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RawMessage {
    /// UNIX epoch nanoseconds
    pub timestamp: u64,
    /// Topic ID
    pub topic_id: u16,
    /// CDR-encoded message
    pub data: Vec<u8>,
}

/// Encoding of a message definition embedded in a bag file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefinitionEncoding {
    /// Concatenated `.msg` definitions, `ros2msg`.
    Ros2Msg,
    /// Concatenated `.idl` definitions, `ros2idl`.
    Ros2Idl,
}

impl DefinitionEncoding {
    /// Returns the encoding for the name stored in a bag file, or `None` if it is not supported.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "ros2msg" => Some(Self::Ros2Msg),
            "ros2idl" => Some(Self::Ros2Idl),
            _ => None,
        }
    }
}

/// Message definition embedded in a bag file, including the definitions of its dependencies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageDefinition {
    /// Name of ROS message type, such as `foo_msgs/msg/Foo`.
    pub type_name: String,
    /// Encoding of the definition text.
    pub encoding: DefinitionEncoding,
    /// Definition text.
    pub text: String,
}
