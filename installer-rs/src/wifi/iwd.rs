//! Работа с iwd в рабочем потоке. Идентификатор сети — путь объекта iwd,
//! имя сети предназначено только для отображения в интерфейсе.
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use gtk4::{gio, glib};
use gio::{DBusCallFlags, DBusConnection};
use glib::{Variant, variant::ObjectPath, prelude::ToVariant};

const SERVICE: &str = "net.connman.iwd";
const STATION: &str = "net.connman.iwd.Station";
const NETWORK: &str = "net.connman.iwd.Network";
const AGENT: &str = "/org/ouvertlinux/InstallerRs/Agent";
const AGENT_XML: &str = r#"<node><interface name="net.connman.iwd.Agent">
    <method name="RequestPassphrase"><arg type="o" direction="in"/><arg type="s" direction="out"/></method>
    <method name="Cancel"><arg type="s" direction="in"/></method>
    <method name="Release"/>
</interface></node>"#;

type Properties = BTreeMap<String, Variant>;
type Objects = BTreeMap<ObjectPath, BTreeMap<String, Properties>>;
type Items = Vec<(String, String)>;

fn bus() -> Option<DBusConnection> {
    if !crate::sys::is_live_root() {
        return None;
    }
    gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE).ok()
}

fn call(bus: &DBusConnection, path: &str, interface: &str, method: &str, args: Option<&Variant>) -> Option<Variant> {
    bus.call_sync(Some(SERVICE), path, interface, method, args, None,
        DBusCallFlags::NONE, 3000, gio::Cancellable::NONE).ok()
}

fn objects(bus: &DBusConnection) -> Option<Objects> {
    let data = call(bus, "/", "org.freedesktop.DBus.ObjectManager", "GetManagedObjects", None)?;
    data.get::<(Objects,)>().map(|(v,)| v)
}

pub fn devices() -> Items {
    let Some(all) = bus().as_ref().and_then(objects) else { return Vec::new() };
    all.into_iter().filter_map(|(path, interfaces)| {
        interfaces.get(STATION)?;
        let name = interfaces.get("net.connman.iwd.Device")?.get("Name")?.str()?;
        Some((path.into(), name.into()))
    }).collect()
}

fn station_networks(bus: &DBusConnection, device: &str) -> Option<Items> {
    let _ = call(bus, device, STATION, "Scan", None);
    let deadline = Instant::now() + Duration::from_secs(8);
    let dev = ObjectPath::try_from(device).ok()?;
    loop {
        std::thread::sleep(Duration::from_millis(250));
        let all = objects(bus)?;
        let scanning = all.get(&dev)?.get(STATION)?.get("Scanning")?.get::<bool>()?;
        if !scanning || Instant::now() >= deadline {
            let (ordered,) = call(bus, device, STATION, "GetOrderedNetworks", None)?
                .get::<(Vec<(ObjectPath, i16)>,)>()?;
            return Some(ordered.into_iter().filter_map(|(id, _)| {
                let network = all.get(&id)?.get(NETWORK)?;
                let ssid = network.get("Name")?.str()?;
                let kind = network.get("Type")?.str()?;
                if !matches!(kind, "psk" | "open") || ssid.is_empty() { return None; }
                Some((id.into(), format!("{ssid} ({kind})")))
            }).collect());
        }
    }
}

pub fn scan(device: &str) -> Items {
    bus().and_then(|b| station_networks(&b, device)).unwrap_or_default()
}

fn agent_call(bus: &DBusConnection, method: &str) -> Option<Variant> {
    let path = ObjectPath::try_from(AGENT).ok()?;
    call(bus, "/net/connman/iwd", "net.connman.iwd.AgentManager", method, Some(&(path,).to_variant()))
}

fn connect_inner(device: &str, network: &str, passphrase: String) -> Option<bool> {
    let bus = bus()?;
    let id = ObjectPath::try_from(network).ok()?;
    let all = objects(&bus)?;
    let properties = all.get(&id)?.get(NETWORK)?;
    if properties.get("Device")?.get::<ObjectPath>()?.as_str() != device {
        return None;
    }
    if properties.get("Connected")?.get::<bool>()? {
        return Some(true);
    }
    let secured = match properties.get("Type")?.str()? {
        "psk" => true,
        "open" if passphrase.is_empty() => false,
        _ => return None,
    };
    // Ограничиваем выдачу секрета текущим владельцем имени iwd и одной сетью.
    let (owner,) = bus.call_sync(Some("org.freedesktop.DBus"), "/org/freedesktop/DBus",
        "org.freedesktop.DBus", "GetNameOwner", Some(&(SERVICE,).to_variant()), None,
        DBusCallFlags::NONE, 3000, gio::Cancellable::NONE).ok()?.get::<(String,)>()?;
    let info = gio::DBusNodeInfo::for_xml(AGENT_XML).ok()?.lookup_interface("net.connman.iwd.Agent")?;
    let sender_id = owner.clone();
    let registration = bus.register_object(AGENT, &info)
        .method_call(move |_, sender, _, _, method, args, reply| {
            if sender == Some(sender_id.as_str()) {
                if matches!(method, "Cancel" | "Release") {
                    reply.return_value(None);
                    return;
                }
                if method == "RequestPassphrase" && secured && !passphrase.is_empty()
                    && args.get::<(ObjectPath,)>().is_some_and(|(p,)| p == id)
                {
                    reply.return_value(Some(&(passphrase.as_str(),).to_variant()));
                    return;
                }
            }
            reply.return_dbus_error("net.connman.iwd.Agent.Error.Canceled", "Canceled");
        }).build().ok()?;
    let success = if agent_call(&bus, "RegisterAgent").is_some() {
        let result = glib::MainContext::ref_thread_default().block_on(
            bus.call_future(Some(&owner), network, NETWORK, "Connect", None, None, DBusCallFlags::NONE, 45000)
        );
        let _ = agent_call(&bus, "UnregisterAgent");
        result.is_ok()
    } else {
        false
    };
    let _ = bus.unregister_object(registration);
    Some(success)
}

pub fn connect(device: &str, network: &str, passphrase: String) -> bool {
    glib::MainContext::new()
        .with_thread_default(|| connect_inner(device, network, passphrase))
        .ok().flatten().unwrap_or(false)
}
