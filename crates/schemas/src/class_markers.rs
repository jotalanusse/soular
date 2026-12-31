#[doc(hidden)]
#[macro_export]
macro_rules! class_markers {
    ($($class:ident = $class_id:literal, $row:literal;)*) => {$(
        #[doc = concat!("`", stringify!($class), "`, class id ", stringify!($class_id), ".")]
        #[derive(Debug, Clone, Copy)]
        pub struct $class;
        impl $crate::ViewClass for $class {
            type Module = super::Module;
            const NAME: &'static str = stringify!($class);
            const CLASS_ID: soular_ids::ClassId = soular_ids::ClassId($class_id);
            const ROW: u32 = $row;
        }
    )*};
}
