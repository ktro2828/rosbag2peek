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
    /// Time when the message was recorded in nanoseconds since the Unix epoch, which is the same
    /// clock as [`BagStats::start_ns`](crate::BagStats::start_ns).
    pub timestamp: u64,
    /// Topic ID
    pub topic_id: u16,
    /// CDR-encoded message
    pub data: Vec<u8>,
}

/// Information of a recorded message without its data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MessageInfo {
    /// Time when the message was recorded, which is the same as [`RawMessage::timestamp`].
    pub log_time: u64,
    /// Size of the message data in bytes.
    ///
    /// It is the compressed size if messages were compressed one by one before they were stored,
    /// but compression by the storage, such as chunks of MCAP, does not affect it.
    pub size: u64,
    pub stamp: Stamp,
}

impl MessageInfo {
    /// Returns the time in seconds from the stamp to when the message was recorded, or `None` if
    /// the stamp is unknown or not set. It is negative if the stamp is later.
    pub fn delay_sec(&self) -> Option<f64> {
        match self.stamp {
            Stamp::Ns(ns) if ns != 0 => {
                Some((i128::from(self.log_time) - i128::from(ns)) as f64 / 1e9)
            }
            _ => None,
        }
    }
}

/// Stamp that a message has at the beginning of its data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stamp {
    /// The message type does not start with a stamp, or stamps were not requested.
    None,
    /// The stamp is unknown, because the definition of the message type is not available, or the
    /// data is broken or compressed.
    Unreadable,
    /// Nanoseconds since the Unix epoch, which is 0 if the stamp is not set.
    Ns(i64),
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
