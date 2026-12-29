use std::collections::HashSet;
use std::ptr;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, Weak};
use std::thread;

use anyhow::Context;
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Environment8;
use webview2_com::ProcessInfosChangedEventHandler;
use windows::core::{implement, w, IUnknown, Interface, Ref, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    eRender, EDataFlow, ERole, IAudioSessionControl, IAudioSessionControl2, IAudioSessionManager2,
    IAudioSessionNotification, IAudioSessionNotification_Impl, IMMDevice, IMMDeviceCollection,
    IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator,
    DEVICE_STATE, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};
use wry::{WebView, WebViewExtWindows};

use crate::platform::logging;

type Pids = HashSet<u32>;
type SharedPids = Arc<Mutex<Pids>>;

const DISPLAY_NAME: PCWSTR = w!("FeedlessYT");

#[derive(Clone)]
struct SessionLabels {
    pids: SharedPids,
    icon_path: Option<HSTRING>,
}

impl SessionLabels {
    fn owns(&self, pid: u32) -> bool {
        self.pids
            .lock()
            .map(|pids| pids.contains(&pid))
            .unwrap_or(false)
    }
}

pub(crate) struct Mixer {
    environment: ICoreWebView2Environment8,
    token: i64,
    sender: Arc<Sender<Message>>,
}

enum Message {
    PidsChanged,
    EndpointsChanged,
}

impl Mixer {
    pub(crate) fn attach(view: &WebView) -> Option<Self> {
        try_attach(view)
            .map_err(|error| log_failure("attach", format!("{error:#}")))
            .ok()
    }
}

impl Drop for Mixer {
    fn drop(&mut self) {
        // SAFETY: token was returned by a successful registration on this live environment.
        let _ = unsafe { self.environment.remove_ProcessInfosChanged(self.token) };
    }
}

fn try_attach(view: &WebView) -> anyhow::Result<Mixer> {
    let environment: ICoreWebView2Environment8 =
        view.environment().cast().context("environment")?;
    let labels = SessionLabels {
        pids: Arc::new(Mutex::new(Pids::new())),
        icon_path: executable_icon_path(),
    };
    let (sender, receiver) = mpsc::channel();
    let sender = Arc::new(sender);
    let handler_labels = labels.clone();
    let handler_sender = Arc::downgrade(&sender);
    let handler = ProcessInfosChangedEventHandler::create(Box::new(move |environment, _| {
        let next = environment
            .and_then(|environment| environment.cast::<ICoreWebView2Environment8>().ok())
            .and_then(|environment| process_ids(&environment).ok())
            .unwrap_or_default();
        replace_pids(&handler_labels.pids, next);
        if let Some(sender) = handler_sender.upgrade() {
            let _ = sender.send(Message::PidsChanged);
        }
        Ok(())
    }));
    let mut token = 0_i64;
    // SAFETY: environment and handler are live; token receives the registration.
    unsafe { environment.add_ProcessInfosChanged(&handler, &mut token) }.context("events")?;
    let mixer = Mixer {
        environment,
        token,
        sender,
    };
    replace_pids(
        &labels.pids,
        process_ids(&mixer.environment).context("processes")?,
    );
    let worker_sender = Arc::downgrade(&mixer.sender);
    thread::Builder::new()
        .name("feedless-mixer".to_owned())
        .spawn(move || run_worker(receiver, labels, worker_sender))
        .context("worker")?;
    Ok(mixer)
}

fn executable_icon_path() -> Option<HSTRING> {
    let mut path = match std::env::current_exe() {
        Ok(path) => path.into_os_string(),
        Err(error) => {
            log_failure("icon path", error);
            return None;
        }
    };
    path.push(",-1");
    Some(path.into())
}

#[implement(IAudioSessionNotification)]
struct SessionLabeler {
    labels: SessionLabels,
}

impl IAudioSessionNotification_Impl for SessionLabeler_Impl {
    fn OnSessionCreated(&self, newsession: Ref<'_, IAudioSessionControl>) -> Result<()> {
        let Some(control) = newsession.as_ref() else {
            return Ok(());
        };
        let Ok(control) = control.cast::<IAudioSessionControl2>() else {
            return Ok(());
        };
        // SAFETY: control is live.
        let Ok(pid) = (unsafe { control.GetProcessId() }) else {
            return Ok(());
        };
        if self.labels.owns(pid) {
            if let Err(error) = label_session(&control, &self.labels) {
                log_failure("session", error);
            }
        }
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct EndpointListener {
    sender: Weak<Sender<Message>>,
}

impl EndpointListener {
    fn refresh(&self) {
        if let Some(sender) = self.sender.upgrade() {
            let _ = sender.send(Message::EndpointsChanged);
        }
    }
}

impl IMMNotificationClient_Impl for EndpointListener_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        self.refresh();
        Ok(())
    }

    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        self.refresh();
        Ok(())
    }

    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        self.refresh();
        Ok(())
    }

    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> Result<()> {
        self.refresh();
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        self.refresh();
        Ok(())
    }
}

struct EndpointRegistration {
    manager: IAudioSessionManager2,
    notification: IAudioSessionNotification,
}

impl Drop for EndpointRegistration {
    fn drop(&mut self) {
        // SAFETY: manager and notification stay live for the unregister call.
        let _ = unsafe {
            self.manager
                .UnregisterSessionNotification(&self.notification)
        };
    }
}

struct ActiveEndpoint {
    id: String,
    registration: EndpointRegistration,
}

fn process_ids(environment: &ICoreWebView2Environment8) -> Result<Pids> {
    // SAFETY: environment is a live COM interface; returned infos are released on drop.
    unsafe {
        let infos = environment.GetProcessInfos()?;
        let mut count = 0_u32;
        infos.Count(&mut count)?;
        let mut pids = HashSet::with_capacity(count as usize);
        for index in 0..count {
            let mut pid = 0_i32;
            infos.GetValueAtIndex(index)?.ProcessId(&mut pid)?;
            pids.extend((pid > 0).then_some(pid as u32));
        }
        Ok(pids)
    }
}

fn replace_pids(shared: &SharedPids, next: Pids) {
    if let Ok(mut pids) = shared.lock() {
        *pids = next;
    }
}

fn run_worker(receiver: Receiver<Message>, labels: SessionLabels, sender: Weak<Sender<Message>>) {
    // SAFETY: this worker owns its COM initialization for the duration of the thread.
    if let Err(error) = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok() {
        return log_failure("com", error);
    }
    worker_loop(receiver, &labels, sender);
    // SAFETY: balances the successful CoInitializeEx above after all COM values drop.
    unsafe { CoUninitialize() };
}

fn worker_loop(receiver: Receiver<Message>, labels: &SessionLabels, sender: Weak<Sender<Message>>) {
    // SAFETY: CoInitializeEx succeeded on this thread and the result drops before uninit.
    let enumerator: IMMDeviceEnumerator =
        match unsafe { CoCreateInstance(&MMDeviceEnumerator, None::<&IUnknown>, CLSCTX_ALL) } {
            Ok(enumerator) => enumerator,
            Err(error) => return log_failure("enumerator", error),
        };
    let listener: IMMNotificationClient = EndpointListener { sender }.into();
    let listener_registered =
        match unsafe { enumerator.RegisterEndpointNotificationCallback(&listener) } {
            Ok(()) => true,
            Err(error) => {
                log_failure("endpoint events", error);
                false
            }
        };
    let mut endpoints = Vec::new();
    refresh_endpoints(&enumerator, labels, &mut endpoints);
    loop {
        match receiver.recv() {
            Ok(Message::PidsChanged) => rescan_endpoints(&endpoints, labels),
            Ok(Message::EndpointsChanged) => refresh_endpoints(&enumerator, labels, &mut endpoints),
            Err(_) => break,
        }
    }
    endpoints.clear();
    if listener_registered {
        // SAFETY: listener was registered on this live enumerator above.
        let _ = unsafe { enumerator.UnregisterEndpointNotificationCallback(&listener) };
    }
}

fn refresh_endpoints(
    enumerator: &IMMDeviceEnumerator,
    labels: &SessionLabels,
    active: &mut Vec<ActiveEndpoint>,
) {
    let devices = match active_devices(enumerator) {
        Ok(devices) => devices,
        Err(error) => return log_failure("endpoints", error),
    };
    let ids: HashSet<&str> = devices.iter().map(|(id, _)| id.as_str()).collect();
    active.retain(|endpoint| ids.contains(endpoint.id.as_str()));
    for (id, device) in devices {
        if active.iter().any(|endpoint| endpoint.id == id) {
            continue;
        }
        match register_endpoint(&device, labels) {
            Ok(registration) => active.push(ActiveEndpoint { id, registration }),
            Err(error) => log_failure("register", error),
        }
    }
}

fn active_devices(enumerator: &IMMDeviceEnumerator) -> Result<Vec<(String, IMMDevice)>> {
    // SAFETY: enumerator is live; collection drops before return.
    unsafe {
        let collection = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        collect_devices(&collection)
    }
}

fn collect_devices(collection: &IMMDeviceCollection) -> Result<Vec<(String, IMMDevice)>> {
    // SAFETY: collection is live; returned devices keep their own references.
    unsafe {
        let count = collection.GetCount()?;
        let mut devices = Vec::with_capacity(count as usize);
        for index in 0..count {
            let Ok(device) = collection.Item(index) else {
                continue;
            };
            if let Some(id) = device_id(&device) {
                devices.push((id, device));
            }
        }
        Ok(devices)
    }
}

fn device_id(device: &IMMDevice) -> Option<String> {
    // SAFETY: device is live; GetId returns a CoTaskMem string freed here.
    unsafe {
        let id = device.GetId().ok()?;
        let value = id.to_string().ok();
        CoTaskMemFree(Some(id.0.cast()));
        value
    }
}

fn register_endpoint(device: &IMMDevice, labels: &SessionLabels) -> Result<EndpointRegistration> {
    // SAFETY: device is live; registration owns its manager and notification references.
    unsafe {
        let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
        let notification: IAudioSessionNotification = SessionLabeler {
            labels: labels.clone(),
        }
        .into();
        manager.RegisterSessionNotification(&notification)?;
        let registration = EndpointRegistration {
            manager,
            notification,
        };
        if let Err(error) = scan_manager(&registration.manager, labels) {
            log_failure("scan", error);
        }
        Ok(registration)
    }
}

fn rescan_endpoints(active: &[ActiveEndpoint], labels: &SessionLabels) {
    for endpoint in active {
        if let Err(error) = scan_manager(&endpoint.registration.manager, labels) {
            log_failure("scan", error);
        }
    }
}

fn scan_manager(manager: &IAudioSessionManager2, labels: &SessionLabels) -> Result<()> {
    // SAFETY: manager is live; enumerator and session controls drop before return.
    unsafe {
        let sessions = manager.GetSessionEnumerator()?;
        let count = sessions.GetCount()?;
        let mut failure = None;
        for index in 0..count {
            let Ok(control) = sessions
                .GetSession(index)
                .and_then(|control| control.cast::<IAudioSessionControl2>())
            else {
                continue;
            };
            let Ok(pid) = control.GetProcessId() else {
                continue;
            };
            if labels.owns(pid) {
                if let Err(error) = label_session(&control, labels) {
                    failure = failure.or(Some(error));
                }
            }
        }
        failure.map_or(Ok(()), Err)
    }
}

fn label_session(control: &IAudioSessionControl2, labels: &SessionLabels) -> Result<()> {
    let mut failure = None;
    if let Some(icon_path) = &labels.icon_path {
        // SAFETY: control is live and icon_path is a null-terminated HSTRING.
        if let Err(error) = unsafe { control.SetIconPath(icon_path, ptr::null()) } {
            failure = Some(error);
        }
    }
    if !is_labeled(control) {
        // SAFETY: control is live and DISPLAY_NAME is a static null-terminated string.
        if let Err(error) = unsafe { control.SetDisplayName(DISPLAY_NAME, ptr::null()) } {
            failure = failure.or(Some(error));
        }
    }
    failure.map_or(Ok(()), Err)
}

fn is_labeled(control: &IAudioSessionControl2) -> bool {
    // SAFETY: control is live; GetDisplayName returns a CoTaskMem string freed here.
    unsafe {
        let Ok(name) = control.GetDisplayName() else {
            return false;
        };
        let labeled = name.to_string().is_ok_and(|value| value == "FeedlessYT");
        CoTaskMemFree(Some(name.0.cast()));
        labeled
    }
}

fn log_failure(stage: &'static str, error: impl std::fmt::Display) {
    let error = logging::sanitize_untrusted(&error.to_string(), 120);
    logging::warn(format!("player mixer failed stage={stage} error={error}"));
}
