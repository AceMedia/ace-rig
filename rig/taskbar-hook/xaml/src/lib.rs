//! Windows.UI.Xaml, as far as it is used here. `bindings.rs` comes from windows-bindgen 0.65:
//!
//! `--in default --flat --filter` followed by, in Windows.UI.Xaml: UIElement FrameworkElement
//! DependencyObject DependencyProperty XamlRoot Thickness RoutedEventArgs Media.VisualTreeHelper
//! Media.Transform Media.GeneralTransform Media.CompositeTransform Hosting.DesktopWindowXamlSource
//! Hosting.WindowsXamlManager Markup.XamlReader Input.ContextRequestedEventArgs
//! Input.RightTappedRoutedEventArgs Input.RightTappedEventHandler
//! Automation.Peers.FrameworkElementAutomationPeer Automation.Peers.AutomationPeer, and in
//! Windows.Foundation: Point Rect Size TypedEventHandler.
#![cfg(windows)]

mod bindings;
pub use bindings::*;
