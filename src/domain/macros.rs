//! Declarative macros for domain types and string-backed enums.

#[macro_export]
macro_rules! string_enum {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $(
                $(#[$vmeta:meta])*
                $variant:ident => ($str:literal, $label:literal) $(| $alias:literal)*
            ),+ $(,)?
        }
        $($rest:tt)*
    ) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
        #[serde(rename_all = "snake_case")]
        $(#[$meta])*
        pub enum $name {
            $($(#[$vmeta])* $variant),+
        }
        impl $name {
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $str,)+
                }
            }
            pub const fn label(self) -> &'static str {
                match self {
                    $(Self::$variant => $label,)+
                }
            }
        }
        $crate::string_enum!(@opts $name [$($variant => $str $(| $alias)*),+] [display] $($rest)*);
    };

    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $(
                $(#[$vmeta:meta])*
                $variant:ident => $str:literal $(| $alias:literal)*
            ),+ $(,)?
        }
        $($rest:tt)*
    ) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
        #[serde(rename_all = "snake_case")]
        $(#[$meta])*
        pub enum $name {
            $($(#[$vmeta])* $variant),+
        }
        impl $name {
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $str,)+
                }
            }
        }
        $crate::string_enum!(@opts $name [$($variant => $str $(| $alias)*),+] [display] $($rest)*);
    };

    (@opts $name:ident [$($map:tt)*] [display]) => {
        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };

    (@opts $name:ident [$($map:tt)*] [no_display]) => {};

    (@opts $name:ident [$($map:tt)*] [$disp:ident] no_display; $($rest:tt)*) => {
        $crate::string_enum!(@opts $name [$($map)*] [no_display] $($rest)*);
    };

    (@opts $name:ident [$($var:ident => $str:literal $(| $alias:literal)*),+] [$disp:ident] all; $($rest:tt)*) => {
        impl $name {
            pub const ALL: [Self; 0usize $(+ { let _ = Self::$var; 1usize })+] = [$(Self::$var),+];
        }
        $crate::string_enum!(@opts $name [$($var => $str $(| $alias)*),+] [$disp] $($rest)*);
    };

    (@opts $name:ident [$($var:ident => $str:literal $(| $alias:literal)*),+] [$disp:ident] parse_opt; $($rest:tt)*) => {
        impl $name {
            pub fn parse(raw: &str) -> Option<Self> {
                match raw.trim().to_ascii_lowercase().as_str() {
                    $($str $(| $alias)* => Some(Self::$var),)+
                    _ => None,
                }
            }
        }
        $crate::string_enum!(@opts $name [$($var => $str $(| $alias)*),+] [$disp] $($rest)*);
    };

    (@opts $name:ident [$($var:ident => $str:literal $(| $alias:literal)*),+] [$disp:ident] from_str: $err:literal; $($rest:tt)*) => {
        impl std::str::FromStr for $name {
            type Err = String;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                match s.trim().to_ascii_lowercase().as_str() {
                    $($str $(| $alias)* => Ok(Self::$var),)+
                    other => Err(format!(concat!($err, ": {}"), other)),
                }
            }
        }
        $crate::string_enum!(@opts $name [$($var => $str $(| $alias)*),+] [$disp] $($rest)*);
    };

    (@opts $name:ident [$($var:ident => $str:literal $(| $alias:literal)*),+] [$disp:ident] from_str_quoted: $err:literal; $($rest:tt)*) => {
        impl std::str::FromStr for $name {
            type Err = String;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                match s.trim().to_ascii_lowercase().as_str() {
                    $($str $(| $alias)* => Ok(Self::$var),)+
                    other => Err(format!(concat!($err, " '{}'"), other)),
                }
            }
        }
        $crate::string_enum!(@opts $name [$($var => $str $(| $alias)*),+] [$disp] $($rest)*);
    };
}

#[macro_export]
macro_rules! copy_enum {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $($(#[$vmeta:meta])* $variant:ident => $label:literal),+ $(,)?
        }
    ) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
        #[serde(rename_all = "snake_case")]
        $(#[$meta])*
        pub enum $name {
            $($(#[$vmeta])* $variant),+
        }
        impl $name {
            pub const fn label(self) -> &'static str {
                match self {
                    $(Self::$variant => $label,)+
                }
            }
        }
    };
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $($(#[$vmeta:meta])* $variant:ident),+ $(,)?
        }
    ) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
        #[serde(rename_all = "snake_case")]
        $(#[$meta])*
        pub enum $name {
            $($(#[$vmeta])* $variant),+
        }
    };
}
