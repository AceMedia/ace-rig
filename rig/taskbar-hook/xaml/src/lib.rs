//! Windows.UI.Xaml, as far as it is used here. `bindings.rs` comes from windows-bindgen 0.65:
//!
//! `--in default --flat --filter` followed by, in Windows.UI.Xaml: UIElement FrameworkElement
//! DependencyObject DependencyProperty XamlRoot Thickness Media.VisualTreeHelper Media.Transform
//! Media.GeneralTransform Media.CompositeTransform Hosting.DesktopWindowXamlSource
//! Hosting.WindowsXamlManager Markup.XamlReader, and in Windows.Foundation: Point Rect Size.
#![cfg(windows)]

mod bindings;
pub use bindings::*;
