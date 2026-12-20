//! agentdesk-core：面向 AI 智能体的桌面交互核心能力。
//!
//! 分层：
//! - [`a11y`]     AT-SPI 无障碍树（按文本定位控件、点击、设值）——效率主路径
//! - [`capture`]  截图（cosmic-screenshot 等后端）与裁剪编码
//! - [`input`]    键盘/鼠标注入（ydotool/uinput），文本输入自动选路
//! - [`clipboard`] 剪贴板读写（wl-clipboard）
//! - [`env`]      会话环境探测与无障碍启用
//! - [`doctor`]   一体化环境自检
//! - [`gate`]     输入权限门（键鼠注入前弹窗确认）
//! - [`highlight`] 屏幕高亮标注（矩形框+文字浮层，截图时自动隐藏）
//! - [`store`]    快照持久化（跨进程解析 element_id）

pub mod a11y;
pub mod capture;
pub mod clipboard;
pub mod doctor;
pub mod env;
pub mod gate;
pub mod highlight;
pub mod input;
pub mod store;
pub mod util;
