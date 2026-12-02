//! Main-thread adapter for the Viewer3D point preview (GeoKernel3D_* C ABI).
use libloading::Library;
use std::{
    ffi::{c_char, c_void, CStr, CString},
    marker::PhantomData,
    path::Path,
    rc::Rc,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Handle = *mut c_void;

#[repr(C)]
#[derive(Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[link(name = "user32")]
extern "system" {
    fn GetClientRect(hwnd: Handle, rect: *mut Rect) -> i32;
}

pub struct PointCloud {
    handle: Handle,
    parent: Handle,
    destroy: unsafe extern "C" fn(Handle),
    error: unsafe extern "C" fn() -> *const c_char,
    resize: unsafe extern "C" fn(Handle, i32, i32) -> i32,
    load: unsafe extern "C" fn(Handle, *const c_char, i32) -> i32,
    style: unsafe extern "C" fn(Handle, i32) -> i32,
    state: unsafe extern "C" fn(Handle, *mut *const c_char) -> i32,
    poll: unsafe extern "C" fn(Handle) -> i32,
    reset: unsafe extern "C" fn(Handle) -> i32,
    size: (i32, i32),
    _library: Library,
    _main_thread: PhantomData<Rc<()>>,
}

impl PointCloud {
    /// Safety: main Qt GUI thread only; parent must outlive this adapter.
    pub unsafe fn new(parent: usize, library: &Path) -> Result<Self> {
        let dll = Library::new(library)?;
        let create = *dll.get::<unsafe extern "C" fn(Handle) -> Handle>(b"GeoKernel3D_CreatePointCloud")?;
        // Resolve every symbol before allocating the native object.
        let destroy = *dll.get(b"GeoKernel3D_Destroy")?;
        let error: unsafe extern "C" fn() -> *const c_char = *dll.get(b"GeoKernel3D_LastError")?;
        let resize = *dll.get(b"GeoKernel3D_Resize")?;
        let load = *dll.get(b"GeoKernel3D_LoadPointCloud")?;
        let style = *dll.get(b"GeoKernel3D_SetPointCloudStyle")?;
        let state = *dll.get(b"GeoKernel3D_GetPointCloudState")?;
        let poll = *dll.get(b"GeoKernel3D_PollLoad")?;
        let reset = *dll.get(b"GeoKernel3D_ResetCamera")?;
        let handle = create(parent as Handle);
        if handle.is_null() {
            let message = error();
            return Err(if message.is_null() {
                "Viewer3D creation failed".into()
            } else {
                CStr::from_ptr(message)
                    .to_string_lossy()
                    .into_owned()
                    .into()
            });
        }
        Ok(Self {
            handle,
            parent: parent as Handle,
            destroy,
            error,
            resize,
            load,
            style,
            state,
            poll,
            reset,
            size: (0, 0),
            _library: dll,
            _main_thread: PhantomData,
        })
    }

    fn check(&self, code: i32) -> Result<i32> {
        if code < 0 {
            let message = unsafe { (self.error)() };
            return Err(if message.is_null() {
                "Viewer3D failed".into()
            } else {
                unsafe { CStr::from_ptr(message) }
                    .to_string_lossy()
                    .into_owned()
                    .into()
            });
        }
        Ok(code)
    }

    pub fn resize(&mut self) -> Result<()> {
        let mut rect = Rect::default();
        if unsafe { GetClientRect(self.parent, &mut rect) } == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let size = (rect.right - rect.left, rect.bottom - rect.top);
        if size != self.size {
            self.check(unsafe { (self.resize)(self.handle, size.0.max(1), size.1.max(1)) })?;
            self.size = size;
        }
        Ok(())
    }

    pub fn load(&self, path: &Path, limit: i32) -> Result<()> {
        let path = CString::new(path.to_str().ok_or("Point cloud path is not UTF-8")?)?;
        self.check(unsafe { (self.load)(self.handle, path.as_ptr(), limit) })?;
        Ok(())
    }
    /// Point colours: 0 RGB, 1 height, 2 intensity, 3 classification (ASPRS / LiDAR HD codes).
    pub fn style(&self, style: i32) -> Result<()> {
        self.check(unsafe { (self.style)(self.handle, style) })?;
        Ok(())
    }
    pub fn state(&self) -> Result<serde_json::Value> {
        let mut json = std::ptr::null();
        self.check(unsafe { (self.state)(self.handle, &mut json) })?;
        if json.is_null() { return Err("SDK returned no point cloud state".into()); }
        Ok(serde_json::from_slice(unsafe { CStr::from_ptr(json) }.to_bytes())?)
    }
    pub fn poll(&self) -> Result<i32> {
        let code = unsafe { (self.poll)(self.handle) };
        if code == -2 {
            Ok(code)
        } else {
            self.check(code)
        }
    }
    pub fn reset(&self) -> Result<()> {
        self.check(unsafe { (self.reset)(self.handle) })?;
        Ok(())
    }
}
impl Drop for PointCloud {
    fn drop(&mut self) {
        // Native destruction cancels and joins any CPU loader before releasing Vulkan.
        unsafe { (self.destroy)(self.handle) };
    }
}
