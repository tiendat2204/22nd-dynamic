//! UI strings in English, Vietnamese and Simplified Chinese.
//!
//! [`t_in`] looks a key up in a given language; each app's `t("key")` calls it
//! with the current settings language. Strings with a `{n}` placeholder are
//! filled by the caller (`.replace("{n}", …)`).

pub use crate::config::Language;

/// (key, English, Tiếng Việt, 中文)
const STRINGS: &[(&str, &str, &str, &str)] = &[
    // ---- app / menu
    ("app.name", "22nd Dynamic", "22nd Dynamic", "22nd Dynamic"),
    ("studio.title", "Studio", "Studio", "工作室"),
    ("menu.settings", "Settings…", "Cài đặt…", "设置…"),
    ("menu.quit", "Quit 22nd Dynamic", "Thoát 22nd Dynamic", "退出 22nd Dynamic"),
    ("menu.hide_island", "Hide island", "Ẩn đảo", "隐藏灵动岛"),
    ("menu.show_island", "Show island", "Hiện đảo", "显示灵动岛"),
    // ---- sections
    ("section.glass", "Glass", "Kính", "玻璃"),
    ("section.island", "Island", "Đảo", "灵动岛"),
    ("section.lyrics", "Lyrics", "Lời bài hát", "歌词"),
    ("section.media", "Media", "Đa phương tiện", "媒体"),
    ("section.system", "System", "Hệ thống", "系统"),
    ("section.about", "About", "Giới thiệu", "关于"),
    // ---- glass
    ("glass.subtitle", "Material, light and color of the island.", "Chất liệu, ánh sáng và màu sắc của đảo.", "灵动岛的材质、光效与颜色。"),
    ("glass.preview", "Preview", "Xem trước", "预览"),
    ("glass.group.material", "Material", "Chất liệu", "材质"),
    ("glass.group.light", "Light", "Ánh sáng", "光效"),
    ("glass.group.color", "Color", "Màu sắc", "颜色"),
    ("glass.preset", "Style", "Kiểu kính", "样式"),
    ("glass.preset.desc", "Each style sets a matching dim level.", "Mỗi kiểu sẽ đặt sẵn độ tối phù hợp.", "每种样式会设置相应的暗度。"),
    ("glass.liquid", "Liquid", "Lỏng", "液态"),
    ("glass.crystal", "Crystal", "Pha lê", "水晶"),
    ("glass.frosted", "Frosted", "Mờ sương", "磨砂"),
    ("glass.smoked", "Smoked", "Khói", "烟熏"),
    ("glass.dim", "Dim", "Độ tối", "暗度"),
    ("glass.dim.desc", "Darkening over the glass.", "Lớp tối phủ lên kính.", "玻璃上的暗色叠加。"),
    ("glass.rim", "Rim light", "Viền sáng", "边缘光"),
    ("glass.rim.desc", "A thin light along the edge of the island.", "Đường sáng mảnh dọc mép đảo.", "沿灵动岛边缘的细光。"),
    ("glass.rim_intensity", "Rim intensity", "Cường độ viền", "边缘光强度"),
    ("glass.glint", "Glint", "Tia lấp lánh", "闪光"),
    ("glass.glint.desc", "A highlight sweeps the rim when the island opens.", "Một vệt sáng lướt qua viền khi đảo mở ra.", "灵动岛展开时，高光沿边缘扫过。"),
    ("glass.shadow", "Shadow", "Đổ bóng", "阴影"),
    // ---- motion
    ("motion.style", "Animation", "Hoạt ảnh", "动画"),
    (
        "motion.style.desc",
        "Natural uses Apple's springs, Snappy is quicker, Off uses short fades. Off while Reduce Motion is on.",
        "Tự nhiên dùng lò xo kiểu Apple, Nhanh gọn thì nhanh hơn, Tắt chỉ mờ dần ngắn. Luôn tắt khi bật Giảm chuyển động.",
        "自然：采用 Apple 的弹簧动画；灵敏：更快；关闭：仅短暂淡入淡出。开启“减弱动态效果”时始终关闭。",
    ),
    (
        "motion.style.desc.win",
        "Natural uses Apple's springs, Snappy is quicker, Off uses short fades. Off while Windows animation effects are off.",
        "Tự nhiên dùng lò xo kiểu Apple, Nhanh gọn thì nhanh hơn, Tắt chỉ mờ dần ngắn. Luôn tắt khi tắt hiệu ứng hoạt ảnh của Windows.",
        "自然：采用 Apple 的弹簧动画；灵敏：更快；关闭：仅短暂淡入淡出。关闭 Windows 动画效果时始终关闭。",
    ),
    ("motion.snappy", "Snappy", "Nhanh gọn", "灵敏"),
    ("motion.natural", "Natural", "Tự nhiên", "自然"),
    ("motion.off", "Off", "Tắt", "关闭"),
    ("motion.specular", "Specular highlights", "Ánh phản chiếu", "镜面高光"),
    // ---- status (activities, alert cards)
    ("status.working", "Working", "Đang chạy", "进行中"),
    ("status.blocked", "Needs you", "Cần bạn", "需要处理"),
    ("status.done", "Done", "Xong", "已完成"),
    ("status.error", "Error", "Lỗi", "出错"),
    // ---- developer (Rex, long commands)
    ("dev.running", "{n} running", "{n} đang chạy", "{n} 个运行中"),
    ("dev.waiting", "Waiting for you", "Đang chờ bạn", "等待你处理"),
    ("dev.finished", "Finished", "Đã xong", "已完成"),
    ("dev.command", "Command", "Lệnh", "命令"),
    ("dev.failed", "Failed · exit {n}", "Lỗi · mã {n}", "失败 · 退出码 {n}"),
    ("dev.unit.h", "h", "g", "小时"),
    ("dev.unit.m", "m", "ph", "分"),
    ("dev.unit.s", "s", "s", "秒"),
    // ---- Dev page (island tab)
    ("dev.page.tab", "Dev", "Dev", "开发"),
    ("dev.page.agents", "Agents", "Agent", "智能体"),
    ("dev.page.running", "Running", "Đang chạy", "运行中"),
    ("dev.page.ports", "Servers", "Máy chủ", "服务器"),
    ("dev.page.recent", "Recent", "Gần đây", "最近"),
    ("dev.page.empty", "Nothing running", "Chưa có gì đang chạy", "暂无运行内容"),
    ("dev.page.hint", "Run something in Rex, or start Claude Code", "Chạy lệnh trong Rex, hoặc mở Claude Code", "在 Rex 中运行命令，或启动 Claude Code"),
    ("dev.page.now", "just now", "vừa rồi", "刚刚"),
    ("dev.page.ago_m", "{n}m ago", "{n} phút trước", "{n} 分钟前"),
    ("dev.page.ago_h", "{n}h ago", "{n} giờ trước", "{n} 小时前"),
    ("dev.page.badge", "agent waiting", "agent đang chờ", "有智能体在等待"),
    ("dev.page.open", "Open {n}", "Mở {n}", "打开 {n}"),
    ("dev.page.setting", "Dev tab on the island", "Tab Dev trên đảo", "灵动岛上的开发标签页"),
    (
        "dev.page.setting.desc",
        "One page with agents, Rex commands running, dev servers and recent commands. Shown while Rex, long commands or Agents is on.",
        "Một trang gồm agent, lệnh Rex đang chạy, máy chủ dev và lệnh gần đây. Hiện khi Rex, lệnh chạy lâu hoặc Agent đang bật.",
        "一个页面汇总智能体、Rex 中运行的命令、开发服务器和最近的命令。在开启 Rex、长时间命令或智能体时显示。",
    ),
    ("system.group.developer", "Developer", "Nhà phát triển", "开发者"),
    ("dev.rex", "Rex terminal", "Terminal Rex", "Rex 终端"),
    (
        "dev.rex.desc",
        "Commands running in Rex, and blocks that wait for you, finish or fail. Click to go to the block. Idle while Rex is not running.",
        "Lệnh đang chạy trong Rex, và các khối đang chờ bạn, đã xong hoặc lỗi. Nhấn để tới khối đó. Không làm gì khi Rex chưa chạy.",
        "Rex 中正在运行的命令，以及等待你处理、已完成或出错的块。点按可前往该块。Rex 未运行时不工作。",
    ),
    ("dev.long", "Long command finished", "Lệnh chạy lâu đã xong", "长时间命令完成"),
    (
        "dev.long.desc",
        "When a command finishes in a terminal you are not looking at: its name, exit code and how long it ran.",
        "Khi một lệnh chạy xong trong terminal bạn không xem: tên lệnh, mã thoát và thời gian chạy.",
        "当你未在查看的终端中有命令完成时：显示命令名、退出码和运行时长。",
    ),
    ("dev.threshold", "Ran longer than", "Chạy lâu hơn", "运行超过"),
    ("dev.always", "Show when the terminal is in front", "Hiện cả khi terminal đang ở trước", "终端在最前时也显示"),
    (
        "dev.always.desc",
        "Off: no card for a command in the window you are looking at.",
        "Tắt: không hiện thẻ cho lệnh trong cửa sổ bạn đang xem.",
        "关闭：你正在查看的窗口中的命令不显示卡片。",
    ),
    ("dev.output", "Show live output and errors from Rex", "Hiện đầu ra trực tiếp và lỗi từ Rex", "显示 Rex 的实时输出和错误"),
    (
        "dev.output.desc",
        "A command running a while in Rex shows its last line and progress; a failed one shows its first error. Click the error to open its file.",
        "Lệnh chạy lâu trong Rex hiện dòng cuối và tiến độ; lệnh lỗi hiện lỗi đầu tiên. Nhấn vào lỗi để mở tệp của nó.",
        "在 Rex 中运行较久的命令会显示最后一行输出和进度；失败的命令会显示第一个错误。点按错误可打开对应文件。",
    ),
    (
        "dev.vscode.desc.win",
        "Off: the file opens in the app Windows uses for it.",
        "Tắt: tệp mở bằng ứng dụng mặc định của Windows cho loại tệp đó.",
        "关闭：用 Windows 中该类文件的默认应用打开。",
    ),
    ("dev.vscode", "Open error files in VS Code", "Mở tệp lỗi bằng VS Code", "在 VS Code 中打开出错的文件"),
    (
        "dev.vscode.desc",
        "Off: the file opens in the app your Mac uses for it.",
        "Tắt: tệp mở bằng ứng dụng mặc định của máy Mac cho loại tệp đó.",
        "关闭：用 Mac 上该类文件的默认应用打开。",
    ),
    ("dev.ignore", "Ignore", "Bỏ qua", "忽略"),
    (
        "dev.ignore.desc",
        "Interactive and long-running commands, separated by commas.",
        "Lệnh tương tác và lệnh chạy lâu dài, cách nhau bằng dấu phẩy.",
        "交互式和长期运行的命令，用逗号分隔。",
    ),
    ("dev.snippet", "Shell integration", "Tích hợp shell", "Shell 集成"),
    (
        "dev.snippet.desc",
        "For terminals other than Rex, and for exit codes in Rex: add the snippet to your shell's startup file. It calls the 22nd-notify inside the app; nothing is added to PATH.",
        "Cho các terminal khác Rex, và để có mã thoát trong Rex: thêm đoạn mã vào tệp khởi động của shell. Đoạn mã gọi 22nd-notify bên trong ứng dụng; không thêm gì vào PATH.",
        "用于 Rex 以外的终端，以及在 Rex 中获取退出码：将代码片段添加到 shell 的启动文件。它会调用应用内的 22nd-notify，不会修改 PATH。",
    ),
    ("dev.snippet.moved", "Move to Applications first", "Hãy chuyển vào Applications trước", "请先移到“应用程序”"),
    ("dev.snippet.copied", "Copied", "Đã chép", "已拷贝"),
    ("dev.ports", "Dev server ports", "Cổng máy chủ dev", "开发服务器端口"),
    (
        "dev.ports.desc",
        "When a program in Rex starts listening on a port, such as a dev server: a card with Open, which opens it on localhost.",
        "Khi một chương trình trong Rex bắt đầu lắng nghe một cổng, như máy chủ dev: một thẻ có nút Mở, mở cổng đó trên localhost.",
        "当 Rex 中的程序开始监听端口（如开发服务器）时：显示一张带“打开”的卡片，在 localhost 上打开它。",
    ),
    ("dev.ports.open", "Open", "Mở", "打开"),
    ("dev.ports.dismiss", "Dismiss", "Bỏ qua", "关闭"),
    ("dev.hosts", "Remote hosts", "Máy chủ từ xa", "远程主机"),
    (
        "dev.hosts.desc",
        "Also follow the Rex hosts you check: their cards show the host's name. Ports on a host are shown without Open.",
        "Theo dõi cả các máy chủ Rex bạn chọn: thẻ của chúng ghi tên máy chủ. Cổng trên máy chủ từ xa hiện không có nút Mở.",
        "同时关注你勾选的 Rex 主机：其卡片会显示主机名。远程主机上的端口不提供“打开”。",
    ),
    (
        "dev.hosts.desc.win",
        "Also follow these Rex hosts (their names from rex hosts, separated by commas): their cards show the host's name. Ports on a host are shown without Open.",
        "Theo dõi cả các máy chủ Rex này (tên trong rex hosts, cách nhau bằng dấu phẩy): thẻ của chúng ghi tên máy chủ. Cổng trên máy chủ từ xa hiện không có nút Mở.",
        "同时关注这些 Rex 主机（rex hosts 中的名称，用逗号分隔）：其卡片会显示主机名。远程主机上的端口不提供“打开”。",
    ),
    ("dev.hosts.known", "Rex hosts: {list}", "Máy chủ Rex: {list}", "Rex 主机：{list}"),
    ("dev.hosts.none", "No Rex hosts yet. Add one with rex hosts add.", "Chưa có máy chủ Rex. Thêm bằng rex hosts add.", "还没有 Rex 主机。可用 rex hosts add 添加。"),
    ("dev.hosts.unknown", "Rex did not answer. Open Rex, then reopen Studio.", "Rex không phản hồi. Mở Rex rồi mở lại Studio.", "Rex 没有响应。请打开 Rex 后重新打开工作室。"),
    (
        "motion.specular.desc",
        "The light on the rim follows the pointer over the island.",
        "Vệt sáng trên viền đi theo con trỏ khi rê qua đảo.",
        "指针移过灵动岛时，边缘的光随之移动。",
    ),
    ("glass.accent", "Accent color", "Màu nhấn", "强调色"),
    // ---- accents
    ("accent.blue", "Blue", "Xanh dương", "蓝色"),
    ("accent.purple", "Purple", "Tím", "紫色"),
    ("accent.pink", "Pink", "Hồng", "粉色"),
    ("accent.red", "Red", "Đỏ", "红色"),
    ("accent.orange", "Orange", "Cam", "橙色"),
    ("accent.yellow", "Yellow", "Vàng", "黄色"),
    ("accent.green", "Green", "Xanh lá", "绿色"),
    ("accent.graphite", "Graphite", "Than chì", "石墨色"),
    ("accent.album", "Album art", "Theo ảnh bìa", "专辑封面"),
    // ---- island
    ("island.subtitle", "How the island opens and what it shows.", "Cách đảo mở ra và những gì nó hiển thị.", "灵动岛的展开方式与显示内容。"),
    ("island.group.behavior", "Behavior", "Hành vi", "行为"),
    ("island.group.show", "Show in the island", "Hiển thị trên đảo", "在灵动岛中显示"),
    ("island.group.visibility", "Visibility", "Hiển thị", "可见性"),
    ("island.group.developer", "Developer", "Nhà phát triển", "开发者"),
    ("island.hover_open", "Open on hover", "Mở khi di chuột", "悬停时展开"),
    ("island.hover_delay", "Hover delay", "Độ trễ khi di chuột", "悬停延迟"),
    (
        "island.hover_delay.desc",
        "The compact media pill waits at least 300 ms, so a two-finger swipe there can skip the track.",
        "Thanh nhạc thu gọn chờ ít nhất 300 ms để vuốt hai ngón trên đó có thể chuyển bài.",
        "紧凑的媒体胶囊至少等待 300 毫秒，以便在其上双指轻扫切换曲目。",
    ),
    ("island.keep_expanded", "Keep expanded", "Giữ mở rộng", "保持展开"),
    (
        "island.keep_expanded.desc",
        "Pin the island open: it stays expanded when the pointer leaves, until you unpin it.",
        "Ghim đảo ở dạng mở rộng: không tự thu gọn khi rời chuột cho đến khi bỏ ghim.",
        "固定展开：指针移开时不会收起，直到取消固定。",
    ),
    ("island.scale", "Size", "Kích thước", "大小"),
    ("island.hotkey", "Keyboard shortcut", "Phím tắt", "键盘快捷键"),
    ("island.hotkey.desc", "Open or close the island from anywhere with ⌥⌘I.", "Mở hoặc đóng đảo từ bất kỳ đâu bằng ⌥⌘I.", "随时用 ⌥⌘I 打开或关闭灵动岛。"),
    ("island.hotkey.desc.win", "Open or close the island from anywhere with Alt+Win+I.", "Mở hoặc đóng đảo từ bất kỳ đâu bằng Alt+Win+I.", "随时用 Alt+Win+I 打开或关闭灵动岛。"),
    ("island.hotkey.record", "Type shortcut…", "Nhấn phím tắt…", "请按快捷键…"),
    ("island.hotkey.recording", "Press the new shortcut. Esc cancels, Delete clears it.", "Nhấn phím tắt mới. Esc để huỷ, Delete để xoá.", "按下新的快捷键。Esc 取消，Delete 清除。"),
    ("island.hotkey.none", "None", "Không có", "无"),
    ("island.hotkey.err.modifier", "Add ⌃, ⌥ or ⌘ (function keys work alone).", "Thêm ⌃, ⌥ hoặc ⌘ (phím F dùng riêng được).", "请加上 ⌃、⌥ 或 ⌘（功能键可单独使用）。"),
    ("island.hotkey.err.key", "That key can't be used in a shortcut.", "Không dùng được phím này cho phím tắt.", "该键不能用作快捷键。"),
    ("island.show_clock", "Clock", "Đồng hồ", "时钟"),
    ("island.clock_24h", "24-hour clock", "Đồng hồ 24 giờ", "24 小时制"),
    ("island.clock_24h.desc", "Off shows 9:30 PM instead of 21:30.", "Tắt để hiện 9:30 PM thay vì 21:30.", "关闭后显示 9:30 PM 而非 21:30。"),
    ("island.show_battery", "Battery", "Pin", "电池"),
    ("island.show_cpu_ram", "CPU & RAM", "CPU & RAM", "CPU 与内存"),
    ("island.privacy_dots", "Camera & mic indicators", "Đèn báo camera & micro", "摄像头与麦克风指示"),
    ("island.fullscreen_autohide", "Hide in full screen", "Ẩn khi toàn màn hình", "全屏时隐藏"),
    ("island.ghost_mode", "Ghost mode", "Chế độ ẩn hình", "幽灵模式"),
    ("island.ghost_mode.desc", "Hide the island from screenshots and screen sharing.", "Ẩn đảo khỏi ảnh chụp và chia sẻ màn hình.", "在截图和屏幕共享中隐藏灵动岛。"),
    ("island.auto_hide_top_edge", "Auto-hide at top edge", "Tự ẩn ở mép trên", "在顶部边缘自动隐藏"),
    ("island.auto_hide_top_edge.desc", "Displays without a notch only.", "Chỉ cho màn hình không có tai thỏ.", "仅适用于无刘海的显示器。"),
    ("island.group.position", "Position", "Vị trí", "位置"),
    ("position.dock", "Position", "Vị trí", "位置"),
    ("position.dock.desc", "Drag the island to move it. Notch displays keep it in the notch.", "Kéo đảo để di chuyển. Màn hình có tai thỏ giữ đảo trong tai thỏ.", "拖动灵动岛即可移动。带刘海的显示器保持在刘海中。"),
    ("position.dock.desc.win", "Drag the island to move it, on any display.", "Kéo đảo để di chuyển, trên mọi màn hình.", "拖动灵动岛即可移动，可放到任意显示器。"),
    ("position.top_center", "Top center", "Giữa trên", "顶部居中"),
    ("position.top_left", "Top left", "Góc trên trái", "左上角"),
    ("position.top_right", "Top right", "Góc trên phải", "右上角"),
    ("position.custom", "Custom", "Tùy chỉnh", "自定义"),
    ("position.top_offset", "Top offset", "Khoảng cách mép trên", "顶部偏移"),
    ("position.horizontal_offset", "Horizontal offset", "Độ lệch ngang", "水平偏移"),
    ("position.lock", "Lock position", "Khóa vị trí", "锁定位置"),
    ("position.lock.desc", "Prevent moving the island by accident.", "Tránh vô tình kéo di chuyển đảo.", "防止误拖动灵动岛。"),
    ("position.magnetic_snap", "Magnetic snap", "Tự hút cạnh & giữa", "拖动磁吸对齐"),
    ("position.magnetic_snap.desc", "Snap to the top center, corners and edges while dragging.", "Tự bắt dính vào giữa trên, các góc & mép màn hình khi kéo.", "拖动时自动吸附至顶部居中、四角与屏幕边缘。"),
    ("island.fake_notch", "Simulate notch", "Giả lập tai thỏ", "模拟刘海"),
    ("island.fake_notch.desc", "Draw a notch on displays that have none.", "Vẽ tai thỏ trên màn hình không có.", "在无刘海的显示器上绘制刘海。"),
    // ---- lyrics
    ("lyrics.subtitle", "Synced lyrics from LRCLIB and NetEase.", "Lời bài hát đồng bộ từ LRCLIB và NetEase.", "来自 LRCLIB 与网易云的同步歌词。"),
    ("lyrics.group.pill", "Lyrics pill", "Thanh lời bài hát", "歌词胶囊"),
    ("lyrics.group.motion", "Motion", "Chuyển động", "动效"),
    ("lyrics.group.timing", "Timing", "Thời gian", "时间轴"),
    ("lyrics.enabled", "Show synced lyrics", "Hiện lời bài hát đồng bộ", "显示同步歌词"),
    ("lyrics.pill_lines", "Lines", "Số dòng", "行数"),
    ("lyrics.pill_width", "Width", "Độ rộng", "宽度"),
    ("lyrics.width.auto", "Auto", "Tự động", "自动"),
    ("lyrics.width.fixed", "Fixed", "Cố định", "固定"),
    ("lyrics.fixed_width", "Fixed width", "Độ rộng cố định", "固定宽度"),
    ("lyrics.align", "Alignment", "Căn lề", "对齐"),
    ("lyrics.align.left", "Left", "Trái", "左"),
    ("lyrics.align.center", "Center", "Giữa", "居中"),
    ("lyrics.align.right", "Right", "Phải", "右"),
    ("lyrics.show_icon", "Show lyrics icon", "Hiện biểu tượng lời bài hát", "显示歌词图标"),
    ("lyrics.show_translation", "Show translation", "Hiện bản dịch", "显示翻译"),
    ("lyrics.show_translation.desc", "Bilingual lyrics (NetEase): the translation appears under the current line.", "Lời song ngữ (NetEase): bản dịch hiện dưới dòng đang hát.", "双语歌词（网易云）：翻译显示在当前歌词下方。"),
    ("lyrics.transition", "Transition", "Hiệu ứng chuyển", "过渡效果"),
    ("lyrics.transition.fade", "Fade", "Mờ dần", "淡入淡出"),
    ("lyrics.transition.slide", "Slide", "Trượt", "滑动"),
    ("lyrics.transition.wipe", "Wipe", "Quét", "擦除"),
    ("lyrics.transition.instant", "Instant", "Tức thì", "即时"),
    ("lyrics.transition.karaoke", "Karaoke", "Karaoke", "卡拉OK"),
    ("lyrics.transition_speed", "Transition speed", "Tốc độ chuyển", "过渡速度"),
    ("lyrics.global_offset", "Global offset", "Độ lệch chung", "全局偏移"),
    ("lyrics.global_offset.desc", "Positive values show lines later.", "Giá trị dương hiện lời muộn hơn.", "正值会让歌词延后显示。"),
    ("lyrics.auto_bt_offset", "Bluetooth sync", "Đồng bộ Bluetooth", "蓝牙同步"),
    ("lyrics.auto_bt_offset.desc", "Use a separate offset while audio plays on Bluetooth (AirPods lag).", "Dùng độ lệch riêng khi phát qua Bluetooth (AirPods bị trễ).", "蓝牙输出时使用单独的偏移（AirPods 有延迟）。"),
    ("lyrics.bt_offset", "Bluetooth offset", "Độ lệch Bluetooth", "蓝牙偏移"),
    ("lyrics.per_track", "Per-track offsets", "Độ lệch theo bài", "单曲偏移"),
    ("lyrics.per_track.count", "{n} tracks adjusted", "Đã chỉnh {n} bài", "已调整 {n} 首"),
    ("lyrics.per_track.none", "None yet — adjust from the island.", "Chưa có — chỉnh ngay trên đảo.", "暂无，可在灵动岛中调整。"),
    ("lyrics.per_track.clear", "Clear", "Xoá", "清除"),
    ("lyrics.nudge", "Lyric timing for this song", "Thời gian lời cho bài này", "本曲歌词时间"),
    ("lyrics.nudge.earlier", "Lyrics earlier", "Lời sớm hơn", "歌词提前"),
    ("lyrics.nudge.later", "Lyrics later", "Lời muộn hơn", "歌词延后"),
    // ---- media
    ("media.subtitle", "What counts as now playing.", "Những gì được xem là đang phát.", "哪些内容算作正在播放。"),
    ("media.group.sources", "Sources", "Nguồn phát", "来源"),
    ("media.web_browsing_mode", "Web Browsing Mode", "Chế độ duyệt web", "网页浏览模式"),
    ("media.web_browsing_mode.desc", "Ignore short clips and previews playing in web pages.", "Bỏ qua các đoạn video ngắn và bản xem trước trên trang web.", "忽略网页中播放的短视频和预览。"),
    ("media.group.visualizer", "Visualizer", "Hiệu ứng nhạc", "可视化"),
    ("media.visualizer", "Style", "Kiểu", "样式"),
    ("media.visualizer.desc", "What moves beside the artwork while music plays. Off keeps the bars still.", "Hiệu ứng cạnh ảnh bìa khi phát nhạc. Tắt để các cột đứng yên.", "播放音乐时封面旁的动态效果。关闭后条形保持静止。"),
    ("media.visualizer.desc.win", "Bars and Pulse follow the sound playing on this PC; Classic only loops.", "Cột sóng và Nhịp đập theo âm thanh đang phát trên máy; Cổ điển chỉ chạy lặp.", "频谱条与脉冲随本机播放的声音变化；经典仅循环播放动画。"),
    ("media.visualizer.bars", "Bars", "Cột sóng", "频谱条"),
    ("media.visualizer.pulse", "Pulse", "Nhịp đập", "脉冲"),
    ("media.visualizer.classic", "Classic", "Cổ điển", "经典"),
    ("media.visualizer.off", "Off", "Tắt", "关闭"),
    // ---- per-app mixer
    ("media.group.mixer", "Per-app volume", "Âm lượng từng ứng dụng", "按应用调节音量"),
    ("media.per_app_volume", "Per-app volume", "Âm lượng từng ứng dụng", "按应用调节音量"),
    (
        "media.per_app_volume.desc",
        "Set each app's volume under Apps in the output picker. macOS asks to allow audio recording; only apps you turn down or mute play through the island.",
        "Chỉnh âm lượng từng ứng dụng ở mục Ứng dụng trong bảng chọn đầu ra. macOS sẽ hỏi quyền ghi âm thanh; chỉ ứng dụng bạn giảm hoặc tắt tiếng mới phát qua đảo.",
        "在输出选择器的“应用”中调节每个应用的音量。macOS 会请求录制音频的权限；只有你调低或静音的应用才会经由灵动岛播放。",
    ),
    (
        "media.per_app_volume.desc.win",
        "Set each app's volume under Apps in the output picker, like the Windows volume mixer.",
        "Chỉnh âm lượng từng ứng dụng ở mục Ứng dụng trong bảng chọn đầu ra, như bộ trộn âm lượng của Windows.",
        "在输出选择器的“应用”中调节每个应用的音量，与 Windows 音量合成器相同。",
    ),
    ("media.app_levels", "Remembered levels", "Mức đã ghi nhớ", "已记住的音量"),
    ("media.app_levels.count", "{n} apps turned down or muted", "{n} ứng dụng đã giảm hoặc tắt tiếng", "{n} 个应用已调低或静音"),
    ("media.app_levels.none", "None — apps you turn down are remembered here.", "Chưa có — ứng dụng bạn giảm âm lượng sẽ được ghi nhớ ở đây.", "暂无，调低音量的应用会记在这里。"),
    ("media.app_levels.reset", "Reset all", "Đặt lại tất cả", "全部重置"),
    ("island.apps", "Apps", "Ứng dụng", "应用"),
    ("island.mixer.empty", "No app is playing sound", "Không có ứng dụng nào đang phát", "没有应用在播放声音"),
    (
        "island.mixer.blocked",
        "Allow 22nd Dynamic in Privacy & Security › Screen & System Audio Recording",
        "Cho phép 22nd Dynamic trong Quyền riêng tư & Bảo mật › Ghi màn hình & âm thanh hệ thống",
        "请在“隐私与安全性 › 录屏与系统录音”中允许 22nd Dynamic",
    ),
    ("island.mixer.volume", "{n} volume", "Âm lượng {n}", "{n} 音量"),
    ("island.mixer.mute", "Mute", "Tắt tiếng", "静音"),
    ("island.mixer.saved", "Saved {n}%", "Đã lưu {n}%", "已保存 {n}%"),
    ("island.mixer.saved_muted", "Saved: muted", "Đã lưu: tắt tiếng", "已保存：静音"),
    ("island.mixer.cue.muted", "Muted by Per-app volume", "Đang tắt tiếng bởi Âm lượng từng ứng dụng", "已由“按应用调节音量”静音"),
    ("island.mixer.cue.quiet", "Turned down by Per-app volume", "Đang giảm âm lượng bởi Âm lượng từng ứng dụng", "已由“按应用调节音量”调低"),
    ("island.mixer.unmute", "Unmute", "Bật tiếng", "取消静音"),
    // ---- system
    ("system.subtitle", "Activities, startup and language.", "Hoạt động, khởi động và ngôn ngữ.", "活动、启动与语言。"),
    ("system.group.activities", "Activities", "Hoạt động", "活动"),
    ("system.group.general", "General", "Chung", "通用"),
    ("system.replace_hud", "Replace system HUD", "Thay HUD hệ thống", "替换系统 HUD"),
    ("system.replace_hud.desc", "Volume, brightness and keyboard light. Needs Accessibility.", "Âm lượng, độ sáng và đèn bàn phím. Cần quyền Trợ năng.", "音量、亮度与键盘背光。需要辅助功能权限。"),
    ("system.charging", "Charging", "Sạc pin", "充电"),
    ("system.charging.desc", "Show an activity when power is connected.", "Hiện hoạt động khi cắm sạc.", "接入电源时显示活动。"),
    ("system.replace_windows_osd", "Replace Windows volume flyout", "Thay bảng âm lượng của Windows", "替换 Windows 音量浮窗"),
    ("system.replace_windows_osd.desc", "Hide Windows' volume and brightness flyout; the island shows the level instead. It comes back when this is off or the app quits.", "Ẩn bảng âm lượng và độ sáng của Windows; đảo hiển thị mức thay thế. Bảng sẽ hiện lại khi tắt mục này hoặc thoát ứng dụng.", "隐藏 Windows 的音量和亮度浮窗，由灵动岛显示。关闭此项或退出应用时会恢复。"),
    ("system.bluetooth", "Bluetooth devices", "Thiết bị Bluetooth", "蓝牙设备"),
    ("system.bluetooth.desc", "Show AirPods and other devices as they connect.", "Hiện AirPods và thiết bị khác khi kết nối.", "AirPods 等设备连接时显示。"),
    ("system.system_huds", "Keyboard & device HUDs", "HUD bàn phím & thiết bị", "键盘与设备提示"),
    ("system.system_huds.desc", "Show Caps Lock turning on and off.", "Hiện khi bật hoặc tắt Caps Lock.", "显示大写锁定的开启与关闭。"),
    ("system.system_huds.desc.win", "Caps Lock, Num Lock, laptop brightness and USB devices.", "Caps Lock, Num Lock, độ sáng laptop và thiết bị USB.", "大写锁定、数字锁定、笔记本亮度与 USB 设备。"),
    ("system.downloads", "Downloads", "Tải xuống", "下载"),
    ("system.downloads.desc", "Show downloads in progress from the Downloads folder.", "Hiện các tệp đang tải trong thư mục Tải xuống.", "显示“下载”文件夹中正在进行的下载。"),
    ("system.group.alerts", "Alerts", "Cảnh báo", "提醒"),
    ("system.notify_output", "Output device", "Thiết bị phát", "输出设备"),
    ("system.notify_output.desc", "Show where the sound goes when the output changes.", "Hiện nơi phát âm thanh khi đổi thiết bị.", "输出变化时显示声音去向。"),
    ("system.notify_mic", "Microphone mute", "Tắt tiếng micro", "麦克风静音"),
    ("system.notify_mic.desc", "Show when the microphone is muted or unmuted.", "Hiện khi micro bị tắt hoặc bật tiếng.", "麦克风静音或取消静音时显示。"),
    ("system.notify_battery", "Battery", "Pin", "电池"),
    ("system.notify_battery.desc", "Low at 20% and 10%, full, and the charger's power.", "Pin yếu ở 20% và 10%, sạc đầy và công suất sạc.", "20% 与 10% 低电量、充满及充电功率。"),
    ("system.notify_network", "Internet", "Internet", "网络"),
    ("system.notify_network.desc", "Show when the internet goes away or comes back.", "Hiện khi mất hoặc có lại kết nối Internet.", "网络断开或恢复时显示。"),
    // ---- AI usage (Claude Code / Codex limits)
    ("system.group.ai_quota", "AI usage", "Mức dùng AI", "AI 用量"),
    ("quota.enabled", "AI usage", "Mức dùng AI", "AI 用量"),
    ("quota.enabled.desc", "Show how much of your Claude Code and Codex limits is used, and when they reset.", "Hiện mức đã dùng trong hạn mức Claude Code và Codex, và khi nào được đặt lại.", "显示 Claude Code 与 Codex 额度的已用比例及重置时间。"),
    ("quota.claude", "Claude Code", "Claude Code", "Claude Code"),
    ("quota.codex", "Codex", "Codex", "Codex"),
    ("quota.codex.desc", "Read from Codex's session logs on this Mac. No network.", "Đọc từ nhật ký phiên của Codex trên máy Mac này. Không dùng mạng.", "读取本机 Codex 会话日志，不联网。"),
    ("quota.codex.desc.win", "Read from Codex's session logs on this PC. No network.", "Đọc từ nhật ký phiên của Codex trên máy này. Không dùng mạng.", "读取本机 Codex 会话日志，不联网。"),
    ("quota.claude_account", "Use Claude sign-in", "Dùng đăng nhập Claude", "使用 Claude 登录"),
    ("quota.claude_account.desc", "Reads Claude Code's saved login (macOS may ask to allow Keychain access) to get exact limits from Anthropic. The token stays in memory and goes only to Anthropic. Off: an estimate from local logs.", "Đọc thông tin đăng nhập đã lưu của Claude Code (macOS có thể hỏi quyền truy cập Chuỗi khóa) để lấy hạn mức chính xác từ Anthropic. Mã chỉ nằm trong bộ nhớ và chỉ gửi tới Anthropic. Tắt: ước tính từ nhật ký trên máy.", "读取 Claude Code 保存的登录信息（macOS 可能请求钥匙串访问权限），从 Anthropic 获取准确额度。令牌仅保存在内存中，只发送给 Anthropic。关闭：根据本机日志估算。"),
    ("quota.claude_account.desc.win", "Reads Claude Code's saved login file to get exact limits from Anthropic. The token stays in memory and goes only to Anthropic. Off: an estimate from local logs.", "Đọc tệp đăng nhập đã lưu của Claude Code để lấy hạn mức chính xác từ Anthropic. Mã chỉ nằm trong bộ nhớ và chỉ gửi tới Anthropic. Tắt: ước tính từ nhật ký trên máy.", "读取 Claude Code 保存的登录文件，从 Anthropic 获取准确额度。令牌仅保存在内存中，只发送给 Anthropic。关闭：根据本机日志估算。"),
    ("quota.warn", "Warning at", "Cảnh báo ở", "警告阈值"),
    ("quota.critical", "Critical at", "Nguy cấp ở", "严重阈值"),
    ("quota.alerts", "Alerts", "Cảnh báo", "提醒"),
    ("quota.alerts.desc", "Show when usage passes a threshold or a limit resets.", "Hiện khi mức dùng vượt ngưỡng hoặc hạn mức được đặt lại.", "用量超过阈值或额度重置时显示。"),
    ("quota.off", "Off.", "Đang tắt.", "已关闭。"),
    ("quota.waiting", "Waiting for usage…", "Đang chờ số liệu…", "正在等待用量…"),
    ("quota.none", "No usage found.", "Chưa thấy mức dùng.", "未找到用量。"),
    ("quota.login_refused", "Access to the Claude sign-in was refused. Press Refresh to try again.", "Quyền đọc đăng nhập Claude bị từ chối. Bấm Làm mới để thử lại.", "读取 Claude 登录信息被拒绝。点按“刷新”重试。"),
    ("quota.refresh", "Refresh", "Làm mới", "刷新"),
    ("quota.five_hour", "5-hour", "5 giờ", "5 小时"),
    ("quota.weekly", "Weekly", "Tuần", "每周"),
    ("quota.resets_in", "resets in {n}", "đặt lại sau {n}", "{n}后重置"),
    ("quota.tokens", "{n} tokens", "{n} token", "{n} 词元"),
    ("quota.estimate", "estimate", "ước tính", "估算"),
    ("quota.dur.dh", "{d}d {h}h", "{d} ngày {h} giờ", "{d}天{h}小时"),
    ("quota.dur.hm", "{h}h {m}m", "{h} giờ {m} phút", "{h}小时{m}分"),
    ("quota.dur.m", "{m}m", "{m} phút", "{m}分钟"),
    ("quota.dur.lt1m", "<1m", "<1 phút", "不到1分钟"),
    ("monitor.claude_5h", "Claude · 5h", "Claude · 5 giờ", "Claude · 5 小时"),
    ("monitor.claude_week", "Claude · week", "Claude · tuần", "Claude · 每周"),
    ("monitor.codex_5h", "Codex · 5h", "Codex · 5 giờ", "Codex · 5 小时"),
    ("monitor.codex_week", "Codex · week", "Codex · tuần", "Codex · 每周"),
    ("island.notice.quota_used", "{p} at {n}%", "{p} đã dùng {n}%", "{p} 已用 {n}%"),
    ("island.notice.quota_reset", "{p} limit reset", "{p} đã đặt lại hạn mức", "{p} 额度已重置"),
    ("system.group.weather", "Weather", "Thời tiết", "天气"),
    ("weather.enabled", "Weather", "Thời tiết", "天气"),
    ("weather.enabled.desc", "Show the weather for your city from Open-Meteo.", "Hiện thời tiết thành phố của bạn từ Open-Meteo.", "显示来自 Open-Meteo 的所在城市天气。"),
    ("weather.city.none", "No city set.", "Chưa đặt thành phố.", "未设置城市。"),
    ("weather.units", "Units", "Đơn vị", "单位"),
    ("weather.city", "City", "Thành phố", "城市"),
    ("weather.city.desc", "As you would search it: “Hanoi”, “Paris, FR”.", "Như khi bạn tìm kiếm: “Hanoi”, “Paris, FR”.", "按搜索时的写法：“Hanoi”、“Paris, FR”。"),
    ("weather.lookup", "Look up", "Tra cứu", "查询"),
    ("weather.now", "Now", "Hiện tại", "当前"),
    ("weather.off", "Off.", "Đang tắt.", "已关闭。"),
    ("weather.waiting", "Looking up the weather…", "Đang lấy thời tiết…", "正在获取天气…"),
    ("weather.clear", "Clear", "Trời quang", "晴"),
    ("weather.mainly_clear", "Mostly Clear", "Ít mây", "大部晴朗"),
    ("weather.partly_cloudy", "Partly Cloudy", "Có mây rải rác", "多云"),
    ("weather.overcast", "Cloudy", "Nhiều mây", "阴"),
    ("weather.fog", "Fog", "Sương mù", "雾"),
    ("weather.drizzle", "Drizzle", "Mưa phùn", "毛毛雨"),
    ("weather.freezing_drizzle", "Freezing Drizzle", "Mưa phùn băng giá", "冻毛毛雨"),
    ("weather.rain", "Rain", "Mưa", "雨"),
    ("weather.freezing_rain", "Freezing Rain", "Mưa băng", "冻雨"),
    ("weather.snow", "Snow", "Tuyết", "雪"),
    ("weather.snow_grains", "Snow Grains", "Hạt tuyết", "米雪"),
    ("weather.rain_showers", "Showers", "Mưa rào", "阵雨"),
    ("weather.snow_showers", "Snow Showers", "Mưa tuyết", "阵雪"),
    ("weather.thunderstorm", "Thunderstorm", "Dông", "雷暴"),
    ("weather.thunderstorm_hail", "Thunderstorm with Hail", "Dông kèm mưa đá", "雷暴伴冰雹"),
    ("weather.unknown", "Weather", "Thời tiết", "天气"),
    // ---- Calendar (`calendar.*`): Studio rows, the countdown pill, the meeting card
    ("system.group.calendar", "Calendar", "Lịch", "日历"),
    ("calendar.enabled", "Next meeting", "Cuộc họp tiếp theo", "下一个会议"),
    ("calendar.enabled.desc", "Count down to your next meeting from the Calendar app, with a Join button a minute before. Asks for calendar access.", "Đếm ngược tới cuộc họp tiếp theo trong ứng dụng Lịch, kèm nút Tham gia trước một phút. Cần quyền truy cập Lịch.", "倒数到“日历”中的下一个会议，开始前一分钟显示“加入”按钮。需要日历访问权限。"),
    ("calendar.enabled.desc.win", "Count down to your next meeting from the Windows calendar, with a Join button a minute before.", "Đếm ngược tới cuộc họp tiếp theo trong lịch Windows, kèm nút Tham gia trước một phút.", "倒数到 Windows 日历中的下一个会议，开始前一分钟显示“加入”按钮。"),
    ("calendar.lead", "Show countdown", "Hiện đếm ngược", "显示倒计时"),
    ("calendar.lead.choice", "{n} min before", "Trước {n} phút", "提前 {n} 分钟"),
    ("calendar.calendars", "Calendars", "Các lịch", "日历"),
    ("calendar.calendars.desc", "Meetings from these calendars only.", "Chỉ lấy cuộc họp từ các lịch này.", "仅显示这些日历中的会议。"),
    ("calendar.calendars.all", "All calendars", "Tất cả lịch", "所有日历"),
    ("calendar.status", "Status", "Trạng thái", "状态"),
    ("calendar.status.off", "Off.", "Đang tắt.", "已关闭。"),
    ("calendar.status.asking", "Waiting for calendar access…", "Đang chờ quyền truy cập Lịch…", "正在等待日历访问权限…"),
    ("calendar.status.denied", "No access. Allow it in System Settings › Privacy & Security › Calendars.", "Chưa có quyền. Hãy cho phép trong Cài đặt hệ thống › Quyền riêng tư & Bảo mật › Lịch.", "无访问权限。请在“系统设置 › 隐私与安全性 › 日历”中允许。"),
    ("calendar.status.denied.win", "No access. Allow it in Settings › Privacy & security › Calendar.", "Chưa có quyền. Hãy cho phép trong Cài đặt › Quyền riêng tư & bảo mật › Lịch.", "无访问权限。请在“设置 › 隐私和安全性 › 日历”中允许。"),
    ("calendar.status.unavailable", "Not available in this build: Windows gives calendar access only to installed (packaged) apps.", "Không dùng được ở bản này: Windows chỉ cho ứng dụng được cài đặt (đóng gói) đọc lịch.", "此版本不可用：Windows 只允许已安装（打包）的应用读取日历。"),
    ("calendar.status.none", "No meetings in the next 12 hours.", "Không có cuộc họp nào trong 12 giờ tới.", "未来 12 小时内没有会议。"),
    ("calendar.status.next", "Next: {n}", "Tiếp theo: {n}", "下一个：{n}"),
    ("calendar.in", "in {n} min", "{n} phút nữa", "{n} 分钟后"),
    ("calendar.now", "now", "bắt đầu", "现在"),
    ("calendar.ends_in", "ends in {n} min", "còn {n} phút", "还剩 {n} 分钟"),
    ("calendar.join", "Join", "Tham gia", "加入"),
    ("calendar.dismiss", "Dismiss", "Bỏ qua", "忽略"),
    ("calendar.untitled", "Meeting", "Cuộc họp", "会议"),
    ("calendar.app", "Calendar", "Lịch", "日历"),
    ("system.launch_at_login", "Launch at login", "Mở khi đăng nhập", "登录时启动"),
    ("system.language", "Language", "Ngôn ngữ", "语言"),
    ("system.reset", "Reset to defaults", "Khôi phục mặc định", "恢复默认设置"),
    ("system.reset.desc", "Every setting except the language.", "Mọi cài đặt trừ ngôn ngữ.", "除语言外的所有设置。"),
    ("system.reset.button", "Reset…", "Khôi phục…", "恢复…"),
    ("system.reset.confirm", "Reset all settings to their defaults?", "Khôi phục mọi cài đặt về mặc định?", "将所有设置恢复为默认值？"),
    ("system.reset.confirm.desc", "The language stays. Per-track lyric offsets are cleared too.", "Ngôn ngữ được giữ nguyên. Độ lệch lời theo bài cũng bị xoá.", "语言保持不变，单曲歌词偏移也会被清除。"),
    ("system.reset.ok", "Reset", "Khôi phục", "恢复"),
    ("system.reset.cancel", "Cancel", "Huỷ", "取消"),
    ("system.group.notifications", "Notifications", "Thông báo", "通知"),
    ("system.notifications", "Notification banners", "Banner thông báo", "通知横幅"),
    ("system.notifications.desc", "Windows notifications and new messages from Instagram, Messenger, Facebook, Zalo and more, in the island.", "Thông báo Windows và tin nhắn mới từ Instagram, Messenger, Facebook, Zalo… ngay trên đảo.", "在灵动岛中显示 Windows 通知以及 Instagram、Messenger、Facebook、Zalo 等的新消息。"),
    ("system.notifications.duration", "Dismiss after", "Tự ẩn sau", "自动消失时间"),
    ("system.notifications.duration.desc", "How long a banner stays. Hover it to keep it open.", "Thời gian banner hiển thị. Di chuột lên để giữ lại.", "横幅显示的时长。悬停可保持显示。"),
    ("system.notifications.access", "Notification access", "Quyền đọc thông báo", "通知访问权限"),
    ("system.notifications.access.allowed", "Allowed.", "Đã cho phép.", "已允许。"),
    ("system.notifications.access.denied", "Denied: Windows notifications won't show (browser tabs still do). Allow it in Settings › Privacy › Notifications.", "Bị từ chối: thông báo Windows sẽ không hiện (tab trình duyệt vẫn hiện). Hãy cho phép trong Cài đặt › Quyền riêng tư › Thông báo.", "已拒绝：Windows 通知不会显示（浏览器标签页仍会显示）。请在设置 › 隐私 › 通知中允许。"),
    ("system.notifications.access.unknown", "Not decided yet. Windows asks when banners are turned on.", "Chưa quyết định. Windows sẽ hỏi khi bật banner.", "尚未决定。开启横幅时 Windows 会询问。"),
    ("system.notifications.access.unavailable", "This version of Windows doesn't share its notifications.", "Phiên bản Windows này không chia sẻ thông báo.", "此版本的 Windows 无法共享通知。"),
    ("system.notifications.open_settings", "Open Settings", "Mở Cài đặt", "打开设置"),
    ("system.notifications.hide_system", "Hide Windows' own banners", "Ẩn banner của Windows", "隐藏 Windows 自带横幅"),
    ("system.notifications.hide_system.desc", "Each notification pops up once, in the island. Windows' banner setting for those apps comes back when this is off or the app quits.", "Mỗi thông báo chỉ hiện một lần, trên đảo. Cài đặt banner của Windows cho các ứng dụng đó được trả lại khi tắt mục này hoặc thoát ứng dụng.", "每条通知只在灵动岛中弹出一次。关闭此项或退出应用时，会恢复这些应用的 Windows 横幅设置。"),
    ("island.notification.now", "now", "vừa xong", "刚刚"),
    ("island.notification.new", "1 new notification", "1 thông báo mới", "1 条新通知"),
    ("island.notification.news", "{n} new notifications", "{n} thông báo mới", "{n} 条新通知"),
    ("login.enabled", "On — opens when you log in.", "Đang bật — tự mở khi đăng nhập.", "已开启，登录时自动打开。"),
    ("login.off", "Off.", "Đang tắt.", "已关闭。"),
    ("login.approval", "Allow it in System Settings › Login Items.", "Hãy cho phép trong Cài đặt hệ thống › Mục đăng nhập.", "请在系统设置 › 登录项中允许。"),
    ("login.unavailable", "Only available from the installed 22nd Dynamic.app.", "Chỉ dùng được khi chạy bản 22nd Dynamic.app đã cài.", "仅在已安装的 22nd Dynamic.app 中可用。"),
    ("login.error", "Could not change: {n}", "Không thể thay đổi: {n}", "无法更改：{n}"),
    // ---- about
    ("about.tagline", "A native Dynamic Island for macOS.", "Dynamic Island thuần macOS.", "原生 macOS 灵动岛。"),
    ("about.tagline.win", "A native Dynamic Island for Windows.", "Dynamic Island thuần Windows.", "原生 Windows 灵动岛。"),
    ("about.version", "Version {n}", "Phiên bản {n}", "版本 {n}"),
    ("about.github", "View on GitHub", "Xem trên GitHub", "在 GitHub 上查看"),
    ("about.group.credits", "Acknowledgements", "Ghi nhận", "致谢"),
    ("about.mediaremote", "Now Playing via mediaremote-adapter", "Đang phát qua mediaremote-adapter", "“正在播放”由 mediaremote-adapter 提供"),
    ("about.mediaremote.desc", "BSD-3-Clause · © Jonas van den Berg", "BSD-3-Clause · © Jonas van den Berg", "BSD-3-Clause · © Jonas van den Berg"),
    ("about.lyrics_credit", "Lyrics from LRCLIB and NetEase", "Lời bài hát từ LRCLIB và NetEase", "歌词来自 LRCLIB 与网易云"),
    ("about.license", "License", "Giấy phép", "许可证"),
    ("about.license.desc", "Free software under GPL-3.0.", "Phần mềm tự do theo GPL-3.0.", "基于 GPL-3.0 的自由软件。"),
    ("about.copyright", "© 2026 Trieu Tien Dat", "© 2026 Triệu Tiến Đạt", "© 2026 Trieu Tien Dat"),
    ("about.notices", "Third-party notices", "Thông báo bên thứ ba", "第三方声明"),
    ("about.notices.desc", "THIRD_PARTY_NOTICES.md, in the app and on GitHub", "THIRD_PARTY_NOTICES.md, kèm ứng dụng và trên GitHub", "THIRD_PARTY_NOTICES.md，随应用附带，也可在 GitHub 查看"),
    // ---- updates (Studio › About, the island card)
    ("update.group", "Software Update", "Cập nhật phần mềm", "软件更新"),
    ("update.auto", "Check for updates automatically", "Tự động kiểm tra bản cập nhật", "自动检查更新"),
    (
        "update.auto.desc",
        "Once a day, from GitHub. Nothing is downloaded until you choose Update.",
        "Mỗi ngày một lần, từ GitHub. Không tải gì về cho đến khi bạn chọn Cập nhật.",
        "每天一次，来自 GitHub。在你选择“更新”之前不会下载任何内容。",
    ),
    ("update.current", "Version {n}", "Phiên bản {n}", "版本 {n}"),
    ("update.check_now", "Check Now", "Kiểm tra ngay", "立即检查"),
    ("update.status_row", "Status", "Trạng thái", "状态"),
    ("update.release_row", "New version", "Phiên bản mới", "新版本"),
    (
        "update.release_row.desc",
        "Downloads it, checks its signature and reopens the app.",
        "Tải về, kiểm tra chữ ký rồi mở lại ứng dụng.",
        "下载、校验签名并重新打开应用。",
    ),
    ("update.status.idle", "Not checked yet.", "Chưa kiểm tra.", "尚未检查。"),
    ("update.status.checking", "Checking…", "Đang kiểm tra…", "正在检查…"),
    ("update.status.up_to_date", "You’re up to date.", "Bạn đang dùng bản mới nhất.", "已是最新版本。"),
    ("update.status.available", "{n} is available.", "Đã có bản {n}.", "{n} 现已推出。"),
    ("update.status.skipped", "{n} is available (skipped).", "Đã có bản {n} (đã bỏ qua).", "{n} 现已推出（已跳过）。"),
    ("update.status.downloading", "Downloading {n}…", "Đang tải {n}…", "正在下载 {n}…"),
    ("update.status.installing", "Installing {n}… the app will reopen.", "Đang cài {n}… ứng dụng sẽ tự mở lại.", "正在安装 {n}…应用将重新打开。"),
    (
        "update.status.drag",
        "{n} is verified: drag 22nd Dynamic to Applications in the window that opened.",
        "Bản {n} đã được xác minh: kéo 22nd Dynamic vào Applications trong cửa sổ vừa mở.",
        "{n} 已验证：在打开的窗口中将 22nd Dynamic 拖到“应用程序”。",
    ),
    ("update.status.page", "Opened the release page for {n}.", "Đã mở trang phát hành bản {n}.", "已打开 {n} 的发布页面。"),
    ("update.update", "Update", "Cập nhật", "更新"),
    ("update.update_to", "Update to {n}", "Cập nhật lên {n}", "更新到 {n}"),
    ("update.later", "Later", "Để sau", "稍后"),
    ("update.skip", "Skip This Version", "Bỏ qua phiên bản này", "跳过此版本"),
    ("update.skip.row", "Don’t remind me about this version", "Không nhắc lại phiên bản này", "不再提醒此版本"),
    ("update.card.title", "22nd Dynamic {n} is available", "Đã có 22nd Dynamic {n}", "22nd Dynamic {n} 现已推出"),
    ("update.card.subtitle", "A new version is ready to install.", "Phiên bản mới đã sẵn sàng để cài.", "新版本已可安装。"),
    ("update.card.downloading", "Updating to {n}", "Đang cập nhật lên {n}", "正在更新到 {n}"),
    ("update.card.drag", "Drag 22nd Dynamic to Applications", "Kéo 22nd Dynamic vào Applications", "将 22nd Dynamic 拖到“应用程序”"),
    ("update.card.failed", "Update failed", "Cập nhật không thành công", "更新失败"),
    ("update.error.network", "Can’t reach GitHub. Check your connection.", "Không kết nối được GitHub. Hãy kiểm tra mạng.", "无法连接 GitHub，请检查网络。"),
    ("update.error.rate_limited", "GitHub is busy. Try again later.", "GitHub đang bận. Hãy thử lại sau.", "GitHub 繁忙，请稍后再试。"),
    ("update.error.server", "GitHub’s answer wasn’t understood.", "Không đọc được phản hồi của GitHub.", "无法识别 GitHub 的响应。"),
    ("update.error.download", "The download failed.", "Tải xuống không thành công.", "下载失败。"),
    ("update.error.disk", "Couldn’t save the download.", "Không lưu được tệp tải về.", "无法保存下载的文件。"),
    (
        "update.error.signature",
        "The download’s signature isn’t valid, so it was deleted.",
        "Chữ ký của tệp tải về không hợp lệ nên tệp đã bị xoá.",
        "下载文件的签名无效，已删除。",
    ),
    (
        "update.error.unsigned",
        "This release isn’t signed for in-app updates. Get it from the release page.",
        "Bản phát hành này không có chữ ký cho cập nhật trong ứng dụng. Hãy tải ở trang phát hành.",
        "此版本没有用于应用内更新的签名。请从发布页面获取。",
    ),
    ("update.error.mount", "Couldn’t open the disk image.", "Không mở được ảnh đĩa.", "无法打开磁盘映像。"),
    ("update.error.bundle", "The disk image doesn’t hold the expected app.", "Ảnh đĩa không chứa đúng ứng dụng.", "磁盘映像中不是预期的应用。"),
    ("update.error.install", "Couldn’t replace the app.", "Không thay thế được ứng dụng.", "无法替换应用。"),
    ("update.error.package", "The download doesn’t hold the expected app.", "Tệp tải về không chứa đúng ứng dụng.", "下载的文件中不是预期的应用。"),
    (
        "update.status.folder",
        "{n} is verified: unzip it over the 22nd Dynamic folder (the folder that opened holds it).",
        "Bản {n} đã được xác minh: giải nén đè lên thư mục 22nd Dynamic (tệp nằm trong thư mục vừa mở).",
        "{n} 已验证：将其解压覆盖 22nd Dynamic 文件夹（文件在已打开的文件夹中）。",
    ),
    ("update.card.folder", "Unzip the update over 22nd Dynamic", "Giải nén bản cập nhật đè lên 22nd Dynamic", "将更新解压覆盖 22nd Dynamic"),
    // ---- units
    ("unit.ms", "ms", "ms", "毫秒"),
    ("unit.s", "s", "giây", "秒"),
    ("unit.px", "pt", "pt", "pt"),
    // ---- island runtime strings
    ("island.not_playing", "Not Playing", "Không phát", "未在播放"),
    ("island.charging", "Charging", "Đang sạc", "正在充电"),
    ("island.charged", "Fully Charged", "Đã sạc đầy", "已充满"),
    ("island.on_battery", "On Battery", "Đang dùng pin", "使用电池"),
    ("island.low_battery", "Low Battery", "Pin yếu", "电量不足"),
    ("island.connected", "Connected", "Đã kết nối", "已连接"),
    ("island.disconnected", "Disconnected", "Đã ngắt kết nối", "已断开"),
    ("island.focus", "Focus", "Tập trung", "专注"),
    ("island.focus.done", "Focus complete", "Đã xong phiên tập trung", "专注完成"),
    ("island.timer", "Timer", "Hẹn giờ", "计时器"),
    ("island.shelf", "Shelf", "Kệ tệp", "文件架"),
    ("island.drop_files", "Drop files here", "Thả tệp vào đây", "将文件拖到这里"),
    ("island.shelf.empty", "Shelf is empty", "Kệ đang trống", "文件架为空"),
    ("shelf.clear", "Clear", "Xóa", "清空"),
    ("shelf.item", "1 item", "1 mục", "1 项"),
    ("shelf.items", "{n} items", "{n} mục", "{n} 项"),
    ("shelf.share", "Share…", "Chia sẻ…", "共享…"),
    ("shelf.show_in_folder", "Show in folder", "Hiện trong thư mục", "在文件夹中显示"),
    ("shelf.show_in_finder", "Show in Finder", "Hiện trong Finder", "在访达中显示"),
    ("shelf.open", "Open", "Mở", "打开"),
    ("shelf.remove", "Remove from Shelf", "Xóa khỏi kệ", "从文件架移除"),
    ("timer.focusing", "Focusing", "Đang tập trung", "专注中"),
    ("timer.paused", "Paused", "Tạm dừng", "已暂停"),
    ("timer.done", "Done", "Xong", "完成"),
    ("timer.min", "min", "phút", "分钟"),
    // A preset chip's short length ("25m").
    ("timer.chip", "{n}m", "{n}p", "{n}分"),
    // The empty shelf's second line, under "Drop files here".
    (
        "island.shelf.hint",
        "Keep files here to drag out or AirDrop later",
        "Giữ tệp ở đây để kéo ra hoặc AirDrop sau",
        "暂存文件，稍后拖出或隔空投送",
    ),
    (
        "island.shelf.hint.win",
        "Keep files here to drag out or share later",
        "Giữ tệp ở đây để kéo ra hoặc chia sẻ sau",
        "暂存文件，稍后拖出或共享",
    ),
    // ---- VoiceOver / Narrator labels of icon-only controls
    ("a11y.previous", "Previous track", "Bài trước", "上一首"),
    ("a11y.next", "Next track", "Bài tiếp theo", "下一首"),
    ("a11y.play", "Play", "Phát", "播放"),
    ("a11y.pause", "Pause", "Tạm dừng", "暂停"),
    ("a11y.shuffle", "Shuffle", "Phát ngẫu nhiên", "随机播放"),
    ("a11y.repeat", "Repeat", "Lặp lại", "重复播放"),
    ("a11y.output", "Audio output", "Đầu ra âm thanh", "音频输出"),
    ("a11y.position", "Playback position", "Vị trí phát", "播放位置"),
    ("a11y.tab.media", "Media", "Đa phương tiện", "媒体"),
    ("a11y.tab.shelf", "Shelf", "Kệ tệp", "文件架"),
    ("a11y.tab.timer", "Timer", "Hẹn giờ", "计时器"),
    ("a11y.tab.system", "System", "Hệ thống", "系统"),
    ("a11y.settings", "Settings", "Cài đặt", "设置"),
    ("a11y.keep_expanded", "Keep expanded", "Giữ mở rộng", "保持展开"),
    ("a11y.timer.start", "Start timer", "Bắt đầu hẹn giờ", "开始计时"),
    ("a11y.timer.pause", "Pause timer", "Tạm dừng hẹn giờ", "暂停计时"),
    ("a11y.timer.restart", "Restart timer", "Bắt đầu lại hẹn giờ", "重新开始计时"),
    ("a11y.timer.reset", "Reset timer", "Đặt lại hẹn giờ", "重置计时"),
    ("a11y.timer.custom", "Custom duration", "Thời lượng tùy chỉnh", "自定义时长"),
    ("a11y.timer.minutes", "{n} minutes", "{n} phút", "{n} 分钟"),
    ("a11y.airdrop", "AirDrop", "AirDrop", "隔空投送"),
    ("a11y.shelf.clear", "Clear shelf", "Xóa kệ", "清空文件架"),
    ("island.airdrop", "AirDrop", "AirDrop", "隔空投送"),
    ("island.volume", "Volume", "Âm lượng", "音量"),
    ("island.brightness", "Brightness", "Độ sáng", "亮度"),
    ("island.keyboard", "Keyboard", "Bàn phím", "键盘"),
    ("island.muted", "Muted", "Đã tắt tiếng", "已静音"),
    ("island.output", "Output", "Đầu ra", "输出"),
    ("island.output.volume", "Output volume", "Âm lượng đầu ra", "输出音量"),
    ("island.output.current", "Current output", "Đầu ra hiện tại", "当前输出"),
    ("island.output.builtin", "Built-in", "Tích hợp", "内建"),
    ("island.output.headphones", "Headphones", "Tai nghe", "耳机"),
    ("island.output.bluetooth", "Bluetooth", "Bluetooth", "蓝牙"),
    ("island.output.display", "Display", "Màn hình", "显示器"),
    ("island.output.usb", "USB", "USB", "USB"),
    ("island.output.airplay", "AirPlay", "AirPlay", "AirPlay"),
    ("island.sound_settings", "Sound Settings…", "Cài đặt âm thanh…", "声音设置…"),
    ("island.sound_settings.win", "Sound settings", "Cài đặt âm thanh", "声音设置"),
    ("island.lyrics.loading", "Finding lyrics…", "Đang tìm lời bài hát…", "正在查找歌词…"),
    ("island.lyrics.none", "No lyrics", "Không có lời", "暂无歌词"),
    ("island.camera", "Camera in use", "Camera đang bật", "摄像头使用中"),
    ("island.microphone", "Microphone in use", "Micro đang bật", "麦克风使用中"),
    ("island.caps_lock.on", "Caps Lock on", "Caps Lock bật", "大写锁定已开启"),
    ("island.caps_lock.off", "Caps Lock off", "Caps Lock tắt", "大写锁定已关闭"),
    ("island.num_lock.on", "Num Lock on", "Num Lock bật", "数字锁定已开启"),
    ("island.num_lock.off", "Num Lock off", "Num Lock tắt", "数字锁定已关闭"),
    ("island.device.connected", "{n} connected", "Đã kết nối {n}", "{n} 已连接"),
    ("island.device.removed", "{n} removed", "Đã tháo {n}", "{n} 已移除"),
    ("island.device.unnamed", "USB device", "Thiết bị USB", "USB 设备"),
    // ---- Up Next, downloads, system notices, Keep Awake, weather, OTP (Wave C)
    ("island.up_next", "Up Next", "Tiếp theo", "接下来"),
    ("island.download.unnamed", "Download", "Tệp tải xuống", "下载"),
    ("island.download.finished", "Downloaded", "Đã tải xong", "下载完成"),
    ("island.download.reveal", "Click to show in Finder", "Nhấn để xem trong Finder", "点按在访达中显示"),
    ("island.download.reveal.win", "Click to show in folder", "Nhấn để xem trong thư mục", "单击在文件夹中显示"),
    ("island.notice.output", "Sound output", "Đầu ra âm thanh", "声音输出"),
    ("island.notice.mic_muted", "Microphone muted", "Đã tắt micro", "麦克风已静音"),
    ("island.notice.mic_on", "Microphone on", "Đã bật micro", "麦克风已开启"),
    ("island.notice.battery_low", "Battery low", "Pin yếu", "电量不足"),
    ("island.notice.battery_left", "{n}% left", "Còn {n}%", "剩余 {n}%"),
    ("island.notice.battery_full", "Battery full", "Pin đã đầy", "电池已充满"),
    ("island.notice.charging", "Charging", "Đang sạc", "正在充电"),
    ("island.notice.offline", "Offline", "Mất kết nối", "已离线"),
    ("island.notice.offline.desc", "No internet connection", "Không có kết nối Internet", "无网络连接"),
    ("island.notice.online", "Back online", "Đã có mạng", "已恢复联网"),
    ("island.notice.online.desc", "Internet connected", "Đã kết nối Internet", "网络已连接"),
    ("keep_awake", "Keep Awake", "Giữ máy thức", "保持唤醒"),
    ("keep_awake.hour", "Keep Awake for 1 hour", "Giữ máy thức 1 giờ", "保持唤醒 1 小时"),
    ("keep_awake.desc", "Stop the PC from sleeping or the screen going dark. Ends when the app quits.", "Không cho máy ngủ hay tắt màn hình. Kết thúc khi thoát ứng dụng.", "阻止电脑睡眠或屏幕变暗。退出应用时结束。"),
    ("keep_awake.until", "On until {n}", "Bật đến {n}", "开启至 {n}"),
    ("keep_awake.on", "On until turned off", "Bật cho đến khi tắt", "开启，直到关闭"),
    ("keep_awake.off", "Off", "Tắt", "关闭"),
    ("keep_awake.start", "Start", "Bắt đầu", "开始"),
    ("island.hotkey.field", "Shortcut", "Tổ hợp phím", "快捷键"),
    ("island.hotkey.field.desc", "Click the box and press the keys, or type them (Alt+Win+I).", "Bấm vào ô rồi nhấn tổ hợp phím, hoặc gõ (Alt+Win+I).", "点击输入框后按下组合键，或直接输入（Alt+Win+I）。"),
    ("island.hotkey.error.modifier", "Needs Ctrl, Alt or Win.", "Cần Ctrl, Alt hoặc Win.", "需要 Ctrl、Alt 或 Win。"),
    ("island.hotkey.error.key", "Add a key, not only modifiers.", "Thêm một phím, không chỉ phím bổ trợ.", "请添加一个按键，不能只有修饰键。"),
    ("island.hotkey.error.unknown", "Unknown key.", "Phím không hợp lệ.", "未知按键。"),
    ("island.hotkey.error.two", "Only one key after the modifiers.", "Chỉ một phím sau các phím bổ trợ.", "修饰键后只能有一个按键。"),
    ("island.hotkey.ok", "Saved: {n}", "Đã lưu: {n}", "已保存：{n}"),
    ("notification.copy_code", "Copy code", "Sao chép mã", "复制验证码"),
    ("notification.copied", "Copied", "Đã sao chép", "已复制"),
    // ---- system alert cards (Wave C)
    ("island.mic_muted", "Microphone Muted", "Đã tắt micro", "麦克风已静音"),
    ("island.mic_muted.desc", "Others can't hear you", "Người khác không nghe thấy bạn", "其他人听不到你的声音"),
    ("island.mic_on", "Microphone On", "Đã bật micro", "麦克风已开启"),
    ("island.mic_on.desc", "Others can hear you", "Người khác có thể nghe thấy bạn", "其他人可以听到你的声音"),
    ("island.offline", "Offline", "Mất kết nối", "已离线"),
    ("island.offline.desc", "No internet connection", "Không có kết nối Internet", "无网络连接"),
    ("island.online", "Back Online", "Đã có kết nối", "已恢复联网"),
    ("island.online.desc", "Internet connection restored", "Đã khôi phục kết nối Internet", "网络连接已恢复"),
    ("island.adapter", "{n} W adapter", "Bộ sạc {n} W", "{n} W 电源适配器"),
    ("menu.keep_awake", "Keep Awake", "Giữ máy thức", "保持唤醒"),
    ("menu.keep_awake_hour", "Keep Awake for 1 Hour", "Giữ máy thức trong 1 giờ", "保持唤醒 1 小时"),
    ("system.keep_awake", "Keep awake", "Giữ máy thức", "保持唤醒"),
    ("system.keep_awake.desc", "Stop the Mac from sleeping. Ends when the app quits.", "Không cho máy ngủ. Tự tắt khi thoát ứng dụng.", "阻止 Mac 进入睡眠。退出应用时结束。"),
    ("system.keep_awake.on", "On until you turn it off.", "Đang bật cho đến khi bạn tắt.", "已开启，直到你将其关闭。"),
    ("system.keep_awake.until", "On until {n}.", "Đang bật đến {n}.", "已开启，直到 {n}。"),
    ("system.keep_awake.hour", "For 1 hour", "Trong 1 giờ", "1 小时"),
    // ---- System Monitor page
    ("monitor.cpu", "CPU", "CPU", "CPU"),
    ("monitor.ram", "RAM", "RAM", "内存"),
    ("monitor.battery", "Battery", "Pin", "电池"),
    // ---- AI agents (island + Studio)
    ("agent.allow", "Allow", "Cho phép", "允许"),
    ("agent.deny", "Deny", "Từ chối", "拒绝"),
    ("agent.always", "Always Allow", "Luôn cho phép", "始终允许"),
    ("agent.waiting", "Waiting for you", "Đang chờ bạn", "正在等你"),
    ("agent.always_rule", "Always Allow saves {n}", "Luôn cho phép sẽ lưu {n}", "“始终允许”将保存 {n}"),
    ("agents.logos", "Show brand logos", "Hiện logo thương hiệu", "显示品牌标志"),
    ("agents.logos.desc", "Claude, Codex, Gemini, Cursor and Copilot marks on the island. Off: plain symbols.", "Biểu tượng Claude, Codex, Gemini, Cursor và Copilot trên đảo. Tắt: dùng ký hiệu thường.", "在灵动岛上显示 Claude、Codex、Gemini、Cursor 和 Copilot 标志。关闭则使用普通符号。"),
    ("agents.preview_file", "The full list of changes is open in a text file. Apply them?", "Danh sách thay đổi đầy đủ đang mở trong một tệp văn bản. Áp dụng?", "完整的更改列表已在文本文件中打开。要应用吗？"),
    ("agent.hint", "Press Esc to answer in the terminal", "Nhấn Esc để trả lời trong terminal", "按 Esc 在终端中回答"),
    ("section.agents", "Agents", "Tác tử AI", "AI 代理"),
    ("agents.subtitle", "Claude Code and Codex sessions, and messages from your scripts.", "Phiên Claude Code và Codex, cùng tin nhắn từ script của bạn.", "Claude Code 与 Codex 会话，以及来自脚本的消息。"),
    ("agents.enabled", "Show AI agents", "Hiện tác tử AI", "显示 AI 代理"),
    (
        "agents.enabled.desc",
        "Listens on a private local socket that only you can reach. Nothing goes over the network.",
        "Lắng nghe trên một socket cục bộ riêng chỉ bạn truy cập được. Không có gì gửi qua mạng.",
        "仅在只有你能访问的本地私有套接字上监听，不经过网络。",
    ),
    (
        "agents.enabled.desc.win",
        "Listens on a private local pipe that only you can reach. Nothing goes over the network.",
        "Lắng nghe trên một pipe cục bộ riêng chỉ bạn truy cập được. Không có gì gửi qua mạng.",
        "仅在只有你能访问的本地私有管道上监听，不经过网络。",
    ),
    ("agents.approvals", "Answer permission requests", "Trả lời yêu cầu cấp quyền", "回答权限请求"),
    (
        "agents.approvals.desc",
        "Allow or deny a tool from the island. Esc, or no answer in time, leaves it to the terminal.",
        "Cho phép hoặc từ chối công cụ ngay trên đảo. Nhấn Esc hoặc không trả lời kịp thì terminal sẽ hỏi.",
        "在灵动岛上允许或拒绝工具调用。按 Esc 或超时未回答时，交由终端询问。",
    ),
    ("agents.timeout", "Wait for an answer", "Thời gian chờ trả lời", "等待回答"),
    ("agents.timeout.value", "{n} s", "{n} giây", "{n} 秒"),
    ("agents.hooks", "Hooks", "Hook", "钩子"),
    (
        "agents.hooks.desc",
        "Adds 22nd Dynamic's hooks to Claude Code, Codex, Gemini CLI, Cursor and Copilot (the ones installed). You see every change first; a backup is saved next to each file.",
        "Thêm hook của 22nd Dynamic vào Claude Code, Codex, Gemini CLI, Cursor và Copilot (những công cụ đã cài). Bạn xem trước mọi thay đổi; bản sao lưu được lưu cạnh mỗi tệp.",
        "将 22nd Dynamic 的钩子添加到已安装的 Claude Code、Codex、Gemini CLI、Cursor 和 Copilot。所有更改会先给你预览，并在每个文件旁保存备份。",
    ),
    (
        "agents.hooks.desc.win",
        "Adds 22nd Dynamic's hooks to Claude Code, Codex, Gemini CLI, Cursor and Copilot (the ones installed). You see every change first; a backup is saved next to each file.",
        "Thêm hook của 22nd Dynamic vào Claude Code, Codex, Gemini CLI, Cursor và Copilot (những công cụ đã cài). Bạn xem trước mọi thay đổi; bản sao lưu được lưu cạnh mỗi tệp.",
        "将 22nd Dynamic 的钩子添加到已安装的 Claude Code、Codex、Gemini CLI、Cursor 和 Copilot。所有更改会先给你预览，并在每个文件旁保存备份。",
    ),
    ("agents.install", "Install Hooks…", "Cài hook…", "安装钩子…"),
    ("agents.uninstall", "Uninstall Hooks…", "Gỡ hook…", "卸载钩子…"),
    ("agents.installed", "Installed.", "Đã cài.", "已安装。"),
    ("agents.not_installed", "Not installed.", "Chưa cài.", "未安装。"),
    ("agents.preview", "Review the changes", "Xem lại thay đổi", "查看更改"),
    ("agents.apply", "Apply", "Áp dụng", "应用"),
    ("agents.cancel", "Cancel", "Hủy", "取消"),
    ("agents.nothing", "Nothing to change.", "Không có gì để thay đổi.", "没有需要更改的内容。"),
    ("agents.no_agents", "No supported agent was found (Claude Code, Codex, Gemini CLI, Cursor, Copilot).", "Không tìm thấy tác tử nào được hỗ trợ (Claude Code, Codex, Gemini CLI, Cursor, Copilot).", "未找到受支持的代理（Claude Code、Codex、Gemini CLI、Cursor、Copilot）。"),
    ("agents.done", "Done. Backup: {n}", "Xong. Bản sao lưu: {n}", "完成。备份：{n}"),
    ("agents.failed", "Not changed: {n}", "Chưa thay đổi: {n}", "未更改：{n}"),
    (
        "agents.codex_trust",
        "Codex asks you to trust new hooks once: run /hooks in Codex.",
        "Codex yêu cầu tin cậy hook mới một lần: chạy /hooks trong Codex.",
        "Codex 需要你信任新钩子一次：在 Codex 中运行 /hooks。",
    ),
    ("agents.cli", "From scripts: 22nd-notify send --title \"Build\" --body \"passed\"", "Từ script: 22nd-notify send --title \"Build\" --body \"passed\"", "在脚本中：22nd-notify send --title \"Build\" --body \"passed\""),
    // ---- hot process alert (`dyn_core::hot`)
    ("system.group.hot", "Hot processes", "Tiến trình nóng", "高负载进程"),
    ("hot.enabled", "Hot process alert", "Cảnh báo tiến trình nóng", "高负载进程提醒"),
    ("hot.enabled.desc", "A card when one process keeps the CPU busy for minutes or uses a lot of memory. Show opens Activity Monitor; nothing is ever quit.", "Hiện thẻ khi một tiến trình giữ CPU bận nhiều phút hoặc dùng nhiều bộ nhớ. Nút Xem mở Giám sát hoạt động; không bao giờ tự tắt tiến trình.", "某个进程持续数分钟占用 CPU 或占用大量内存时显示卡片。“显示”会打开活动监视器；绝不会结束任何进程。"),
    ("hot.enabled.desc.win", "A card when one process keeps the CPU busy for minutes or uses a lot of memory. Show opens Task Manager; nothing is ever ended.", "Hiện thẻ khi một tiến trình giữ CPU bận nhiều phút hoặc dùng nhiều bộ nhớ. Nút Xem mở Trình quản lý tác vụ; không bao giờ tự tắt tiến trình.", "某个进程持续数分钟占用 CPU 或占用大量内存时显示卡片。“显示”会打开任务管理器；绝不会结束任何进程。"),
    ("hot.cpu", "CPU above", "CPU trên", "CPU 高于"),
    ("hot.cpu.desc", "Percent of one core: 150% is one and a half cores.", "Phần trăm của một nhân: 150% là một nhân rưỡi.", "单核百分比：150% 即一个半核心。"),
    ("hot.minutes", "For at least", "Trong ít nhất", "持续至少"),
    ("hot.memory", "Memory above", "Bộ nhớ trên", "内存高于"),
    ("hot.card.cpu", "{n}% CPU · {m} min", "{n}% CPU · {m} phút", "{n}% CPU · {m} 分钟"),
    ("hot.card.memory", "{n} GB memory", "{n} GB bộ nhớ", "{n} GB 内存"),
    ("hot.show", "Show", "Xem", "显示"),
    ("hot.dismiss", "Dismiss", "Bỏ qua", "忽略"),
    ("unit.min", "min", "phút", "分钟"),
    ("unit.gb", "GB", "GB", "GB"),
    // ---- camera / microphone in use (`dyn_core::privacy`)
    ("island.privacy_dots.desc", "Orange: microphone, green: camera. Names the app as it starts, and on hover.", "Cam: micro, xanh lá: camera. Cho biết ứng dụng khi bắt đầu dùng và khi di chuột.", "橙色：麦克风，绿色：摄像头。开始使用时及悬停时显示应用名称。"),
    ("privacy.mic", "Microphone", "Micro", "麦克风"),
    ("privacy.camera", "Camera", "Camera", "摄像头"),
    ("privacy.mic.one", "{app} is using the microphone", "{app} đang dùng micro", "{app} 正在使用麦克风"),
    ("privacy.mic.many", "{app} are using the microphone", "{app} đang dùng micro", "{app} 正在使用麦克风"),
    ("privacy.mic.unnamed", "Microphone in use", "Micro đang được dùng", "麦克风正在使用"),
    ("privacy.camera.one", "{app} is using the camera", "{app} đang dùng camera", "{app} 正在使用摄像头"),
    ("privacy.camera.many", "{app} are using the camera", "{app} đang dùng camera", "{app} 正在使用摄像头"),
    ("privacy.camera.unnamed", "Camera in use", "Camera đang được dùng", "摄像头正在使用"),
    // ---- Focus: the quiet layer (`dyn_core::focus`)
    ("focus.group", "Focus", "Tập trung", "专注"),
    ("focus.follow", "Quiet the island during Focus", "Làm đảo yên lặng khi Tập trung", "专注时让灵动岛保持安静"),
    (
        "focus.follow.desc",
        "Add 22nd Dynamic in System Settings › Focus › Focus filters to choose per Focus. These values fill what a filter leaves unset.",
        "Thêm 22nd Dynamic trong Cài đặt hệ thống › Tập trung › Bộ lọc tập trung để chọn cho từng chế độ. Các giá trị này dùng cho mục bộ lọc để trống.",
        "在“系统设置 › 专注模式 › 专注模式过滤条件”中添加 22nd Dynamic，即可按专注模式选择。过滤条件未设置的项使用这里的值。",
    ),
    (
        "focus.follow.desc.win",
        "While Windows Focus is on, the island holds back what you choose below. Your settings stay as they are.",
        "Khi bật Tập trung của Windows, đảo tạm giữ lại những gì bạn chọn bên dưới. Cài đặt của bạn không đổi.",
        "Windows 专注开启时，灵动岛会暂缓显示下方所选内容。你的设置保持不变。",
    ),
    ("focus.cards", "Island cards", "Thẻ trên đảo", "灵动岛卡片"),
    (
        "focus.cards.desc",
        "Important: agent permission requests, timer done, a meeting starting now, critical battery.",
        "Quan trọng: yêu cầu cấp quyền của agent, hết giờ hẹn, cuộc họp bắt đầu ngay, pin cực yếu.",
        "重要：代理的权限请求、计时结束、会议即将开始、电量严重不足。",
    ),
    ("focus.cards.all", "All", "Tất cả", "全部"),
    ("focus.cards.important", "Important only", "Chỉ quan trọng", "仅重要"),
    ("focus.cards.none", "None", "Không", "无"),
    ("focus.peeks", "Track peeks", "Xem nhanh bài kế", "曲目预览"),
    ("focus.lyrics", "Lyrics", "Lời bài hát", "歌词"),
    ("focus.sounds", "Sounds", "Âm thanh", "声音"),
    ("focus.status", "Focus status", "Trạng thái Tập trung", "专注状态"),
    ("focus.status.off", "Focus is off", "Tập trung đang tắt", "专注已关闭"),
    ("focus.status.on", "Focus is on — island cards: {n}", "Tập trung đang bật — thẻ trên đảo: {n}", "专注已开启 — 灵动岛卡片：{n}"),
    ("focus.status.ignored", "Focus is on — the island is not quieted", "Tập trung đang bật — đảo không bị làm yên lặng", "专注已开启 — 灵动岛未静音"),
    ("focus.status.unknown", "This system does not report Focus", "Hệ thống này không báo trạng thái Tập trung", "此系统不报告专注状态"),
    // ---- two activities at once (`dyn_core::pair`, `island.multi_activity`)
    ("island.multi_activity", "Second activity", "Hoạt động thứ hai", "第二个活动"),
    (
        "island.multi_activity.desc",
        "Side by side shows both in the island, each with its value. Bubble shows the second as an icon beside it.",
        "Song song hiện cả hai trong đảo, mỗi bên kèm giá trị. Bong bóng hiện hoạt động thứ hai thành biểu tượng bên cạnh.",
        "并排：两个活动都显示在灵动岛内，各带数值。气泡：第二个活动以图标显示在旁边。",
    ),
    ("island.multi_activity.pair", "Side by side", "Song song", "并排"),
    ("island.multi_activity.bubble", "Bubble (iPhone 14–17 style)", "Bong bóng (kiểu iPhone 14–17)", "气泡（iPhone 14–17 样式）"),
    ("island.pair.agents", "{n} agents working", "{n} tác tử đang làm việc", "{n} 个智能体正在工作"),
];

/// Suffix of a platform variant: on this platform `t_in(lang, "about.tagline")` reads the
/// `"about.tagline.win"` row when there is one (strings that say "macOS" in the shared
/// wording). Callers always use the base key.
const PLATFORM_SUFFIX: Option<&str> = if cfg!(windows) { Some(".win") } else { None };

/// The row for `key`: its platform variant first, then the key itself.
fn row(key: &str) -> Option<&'static (&'static str, &'static str, &'static str, &'static str)> {
    let variant = PLATFORM_SUFFIX.and_then(|sfx| STRINGS.iter().find(|r| r.0.strip_suffix(sfx) == Some(key)));
    variant.or_else(|| STRINGS.iter().find(|r| r.0 == key))
}

/// Look `key` up in `lang`. Unknown keys return the key itself (and assert in debug).
pub fn t_in(lang: Language, key: &'static str) -> &'static str {
    match row(key) {
        Some(&(_, en, vi, zh)) => match lang {
            Language::En => en,
            Language::Vi => vi,
            Language::Zh => zh,
        },
        None => {
            debug_assert!(false, "missing i18n key {key}");
            key
        }
    }
}

/// Whether `key` is in the string table.
pub fn has_key(key: &str) -> bool {
    STRINGS.iter().any(|row| row.0 == key)
}

/// The string literals in `src` that look like i18n keys (`"section.name"`:
/// lowercase, dotted, no spaces, first segment shared with a real key).
/// Lets each app lint its own sources: every returned literal should satisfy [`has_key`].
pub fn key_literals(src: &str) -> Vec<&str> {
    let mut found = Vec::new();
    for (i, _) in src.match_indices('"') {
        let rest = &src[i + 1..];
        let Some(end) = rest.find('"') else { continue };
        let lit = &rest[..end];
        let looks_like_key = lit.contains('.')
            && !lit.contains(' ')
            && !lit.contains('/')
            && lit
                .chars()
                .all(|c| c.is_ascii_lowercase() || c == '.' || c == '_' || c.is_ascii_digit())
            && STRINGS.iter().any(|r| r.0.split('.').next() == lit.split('.').next());
        if looks_like_key {
            found.push(lit);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_key_has_all_languages() {
        let mut seen = HashSet::new();
        for &(key, en, vi, zh) in STRINGS {
            assert!(seen.insert(key), "duplicate key {key}");
            assert!(!en.trim().is_empty(), "{key}: empty en");
            assert!(!vi.trim().is_empty(), "{key}: empty vi");
            assert!(!zh.trim().is_empty(), "{key}: empty zh");
            // Placeholders must match across languages.
            let ph = |s: &str| s.matches("{n}").count();
            assert_eq!(ph(en), ph(vi), "{key}: placeholder mismatch vi");
            assert_eq!(ph(en), ph(zh), "{key}: placeholder mismatch zh");
        }
    }

    /// Every key literal used in this crate's own sources exists. (Each app lints
    /// its own sources the same way; see `settings::key_lint` in the app crate.)
    #[test]
    fn every_used_key_exists() {
        for lit in key_literals(include_str!("config.rs")) {
            assert!(has_key(lit), "i18n key {lit:?} used but not defined");
        }
    }

    #[test]
    fn key_scanner_finds_keys() {
        let src = r#"t("section.glass"); "not a key"; "section.nope"; "a/b.c"; "x.y""#;
        assert_eq!(key_literals(src), ["section.glass", "section.nope"]);
        assert!(has_key("section.glass"));
        assert!(!has_key("section.nope"));
    }

    /// Every platform variant overrides a real key (callers use the base key).
    #[test]
    fn platform_variants_have_a_base_key() {
        for &(key, ..) in STRINGS {
            if let Some(base) = key.strip_suffix(".win") {
                assert!(has_key(base), "{key}: no base key {base}");
            }
        }
    }

    #[test]
    fn platform_variant_is_picked_on_its_platform() {
        let tagline = t_in(Language::En, "about.tagline");
        if cfg!(windows) {
            assert_eq!(tagline, "A native Dynamic Island for Windows.");
        } else {
            assert_eq!(tagline, "A native Dynamic Island for macOS.");
        }
        // Keys without a variant are unaffected.
        assert_eq!(t_in(Language::Vi, "shelf.clear"), "Xóa");
    }

    #[test]
    fn vietnamese_has_diacritics() {
        assert_eq!(t_in(Language::Vi, "section.system"), "Hệ thống");
        assert_eq!(t_in(Language::Zh, "section.lyrics"), "歌词");
        assert_eq!(t_in(Language::En, "island.not_playing"), "Not Playing");
    }
}
