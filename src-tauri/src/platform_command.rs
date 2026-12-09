use crate::{credential::PlatformCredential, platform_config};
use lumi::{
    platform::{Binding, InovaCc},
    transport::{
        wire::{CredentialHandle, Method, Post, PostRequest, Wire},
        CredentialSource,
    },
};
use std::{sync::Mutex, time::Duration};
use tauri::AppHandle;

/// Read the active credential's effective server-side permissions; this is a read-only GET.
pub fn platform_run(app: AppHandle, args: String) -> String {
    platform_run_inner(app, args).unwrap_or_else(|message| message)
}

fn platform_run_inner(app: AppHandle, args: String) -> Result<String, String> {
    if !args.trim().is_empty() {
        return Ok("Uso: /platform".into());
    }
    let file = platform_config::path(&app).map_err(|_| "No pude leer la configuración de la plataforma. Abre la configuración de Lumi y revisa la dirección del servicio; si el problema continúa, pide ayuda al administrador.".to_owned())?;
    let config = platform_config::read(&file);
    let base = config.base_address.filter(|s| !s.is_empty()).unwrap_or_else(|| InovaCc.default_base().to_owned());
    if !base.to_ascii_lowercase().starts_with("https://") {
        return Err("La dirección de la plataforma no usa una conexión segura. Pide al administrador que revise la dirección configurada y vuelve a intentarlo.".into());
    }
    let mut wire = Wire::new(&base, "/v1/platform/status");
    wire.method = Method::Get;
    wire.headers.push(("accept".into(), "application/json".into()));
    let (name, prefix) = InovaCc.credential_header();
    wire.credential_header = Some((name.to_owned(), prefix.to_owned()));
    let credential = PlatformCredential::new();
    let result = Mutex::new(None::<Result<String, String>>);
    credential.lend(&mut |handle: CredentialHandle<'_>| {
        let req = PostRequest { wire: &wire, credential: handle, operation_id: "platform-status-read", body: b"", timeout: Duration::from_secs(15), row: None };
        let mut transport = crate::https::HttpsPost;
        let outcome = transport.post(&req).map_err(|_| "No pude conectar con la plataforma. Comprueba tu conexión y la dirección configurada; después vuelve a intentarlo.".to_owned()).and_then(|reply| {
            if reply.status != 200 {
                let code = serde_json::from_slice::<serde_json::Value>(&reply.body).ok().and_then(|v| v.get("error")?.get("code")?.as_str().map(str::to_owned));
                return Err(match (reply.status, code.as_deref()) {
                    (404, _) => "El servidor de IA todavía no ofrece el estado de plataforma. Pide al administrador que habilite la consulta de estado y vuelve a intentarlo.".into(),
                    (401, Some("missing_credentials")) => "No hay una credencial de plataforma guardada. Añade o importa una credencial en la configuración de Lumi y vuelve a intentarlo.".into(),
                    (401, Some("invalid_credentials")) => "La plataforma no acepta esta credencial. Comprueba que siga vigente y solicita una nueva al administrador si fue revocada.".into(),
                    (403, Some("key_disabled" | "organization_disabled" | "organization_not_enabled")) => "La credencial o la organización está desactivada. Pide al administrador que revise su estado de acceso.".into(),
                    (403, Some("capability_not_enabled")) => "La plataforma no permitió consultar el estado de esta llave. Pide al administrador que habilite la consulta de estado para esta aplicación.".into(),
                    (429, _) => "La plataforma recibió demasiadas consultas en poco tiempo. Espera un momento y vuelve a intentarlo.".into(),
                    (500 | 503, _) => "La plataforma no pudo completar la consulta ahora. Inténtalo más tarde; si continúa, comparte este mensaje con el administrador.".into(),
                    _ => "La plataforma no pudo entregar el estado de esta llave. Revisa el acceso configurado o pide ayuda al administrador.".into(),
                });
            }
            String::from_utf8(reply.body).map_err(|_| "La plataforma devolvió datos que Casement no pudo leer. Actualiza Casement y vuelve a intentarlo; si continúa, comparte este mensaje con soporte.".to_owned())
        });
        *result.lock().expect("platform status result") = Some(outcome);
    });
    let response = result.into_inner().map_err(|_| "No pude leer el resultado del estado de plataforma. Reinicia Casement e inténtalo de nuevo; si continúa, pide ayuda al administrador.".to_owned())?.ok_or_else(|| match credential.state() { crate::credential::State::Absent => "No hay una credencial de plataforma guardada. Añade o importa una credencial en la configuración de Lumi y vuelve a intentarlo.".to_owned(), _ => "No pude leer la credencial de plataforma. Comprueba su configuración o pide al administrador que la revise.".to_owned() })??;
    let json: serde_json::Value = serde_json::from_str(&response).map_err(|_| {
        "La plataforma devolvió un estado que esta versión de Casement no reconoce. Actualiza Casement y vuelve a intentarlo.".to_owned()
    })?;
    let caps = json.get("capabilities").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let routes = json.get("routes").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let mut lines = vec!["Estado de la plataforma para esta llave:".to_owned()];
    lines.push(format!(
        "Funciones habilitadas: {}",
        if caps.is_empty() { "ninguna".into() } else { caps.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(", ") }
    ));
    if routes.is_empty() {
        lines.push("Rutas de modelo habilitadas: ninguna".into());
    }
    for r in routes {
        let input = r
            .get("input")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", "))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "unknown".into());
        let output = r
            .get("output")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", "))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "unknown".into());
        let name = r.get("model").and_then(|v| v.as_str()).or_else(|| r.get("id").and_then(|v| v.as_str())).unwrap_or("ruta habilitada");
        let provider = r.get("provider").and_then(|v| v.as_str()).map(|p| format!(" ({p})")).unwrap_or_default();
        let ep = r.get("endpoint").and_then(|v| v.as_str()).unwrap_or("ruta desconocida");
        lines.push(format!("- {name}{provider}: {ep}; entrada {input}; salida {output}"));
    }
    let decision = json.get("decision_runtime").and_then(|v| v.as_str()).unwrap_or("unknown");
    lines.push(format!("Estado del servicio de decisiones: {decision} (esta consulta no lo ejecuta)."));
    lines.push("En esta app, la captura local de imágenes y audio no está habilitada.".into());
    Ok(lines.join("\n"))
}
