//! 可选的预览宿主工具，不参与核心运行时。
use std::future::Future;

/// 在桌面预览中同步等待 GPU 资源初始化。
pub fn block_on<F: Future>(future: F) -> F::Output {
    pollster::block_on(future)
}

/// 从内存解码图片，实际资源缓存和上传由宿主决定。
pub fn load_rgba(bytes: &[u8]) -> Result<image::RgbaImage, String> {
    image::load_from_memory(bytes)
        .map(|image| image.into_rgba8())
        .map_err(|error| error.to_string())
}
