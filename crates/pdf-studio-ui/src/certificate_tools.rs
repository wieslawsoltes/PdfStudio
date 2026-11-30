//! Local certificate tools use the shared Fluent control/spacing system. Passwords
//! are sent directly to the host's transient secret map and never enter UiSnapshot.
use crate::{command, dispatch, state::UiSnapshot, widgets::*};
use ferroui_base::layout::HorizontalAlignment;
use ferroui_base::media::TextWrapping;
use ferroui_controls::TextBox;
use ferroui_view::prelude::*;
use serde_json::{json, Value};

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_owned()
}
fn flag(value: &Value, key: &str) -> bool {
    value[key].as_bool().unwrap_or(false)
}
fn items(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn option(key: &'static str, value: &str) {
    if crate::snapshot().document_tools["draft"][key].as_str() != Some(value) {
        dispatch(json!({"type":"cert-option","key":key,"value":value}));
    }
}
fn input(draft: &Value, label: &'static str, key: &'static str) -> Element {
    field(
        label,
        format!("certificate-{key}"),
        text(draft, key),
        move |value| option(key, value),
    )
}
fn date(unix: Option<u64>) -> String {
    let Some(unix) = unix else {
        return "Not supplied".into();
    };
    // Gregorian civil date from Unix days, independent of the host timezone.
    let z = (unix / 86400) as i64 + 719468;
    let era = z / 146097;
    let day_of_era = z - era * 146097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    if month <= 2 {
        year += 1;
    }
    format!("{year:04}-{month:02}-{day:02}")
}
fn state_label(value: &str) -> &'static str {
    match value {
        "valid" => "Verified",
        "invalid" => "Invalid",
        "indeterminate" => "Not established",
        "unsupported" => "Needs another validator",
        "notChecked" => "Not checked",
        "good" => "Good",
        "revoked" => "Revoked",
        "stale" => "Evidence expired",
        "unknown" => "Unknown",
        _ => "Not checked",
    }
}
fn detail(label: &str, value: impl Into<String>) -> Element {
    let value = value.into();
    stack_panel()
        .spacing(3.0)
        .children([
            caption(label),
            text_block()
                .text(value)
                .text_wrapping(TextWrapping::Wrap)
                .into_element(),
        ])
        .into_element()
}
fn check(label: &str, value: &Value) -> Element {
    let status = value["status"].as_str().unwrap_or("notChecked");
    rsx! {StackPanel{spacing:3.0,
        {detail(label,state_label(status))}
        {if text(value,"message").is_empty(){Element::Empty}else{caption(text(value,"message"))}}
    }}
}
fn signer_report(signer: &Value, index: usize) -> Element {
    let certificate = &signer["certificate"];
    let trust = &signer["trust"];
    let timestamps = items(&signer["timestamps"]);
    rsx! {StackPanel{spacing:10.0,
        {heading(if index==0{"Signer".into()}else{format!("Signer {}",index+1)})}
        {detail("Certificate",text(certificate,"subject"))}
        {check("Signature integrity",&signer["integrity"])}
        {detail("Certificate trust",if flag(trust,"trusted"){ "Trusted by your explicit anchors" }else{ "Not established" })}
        {caption(text(trust,"message"))}
        {check("Revocation",&signer["revocation"])}
        {caption(format!("Certificate validity · {} to {} UTC",date(certificate["validFromUnix"].as_u64()),date(certificate["validUntilUnix"].as_u64())))}
        {if signer["claimedSigningTimeUnix"].is_number(){caption(format!("Signer-claimed date · {} · this is not an independent timestamp",date(signer["claimedSigningTimeUnix"].as_u64())))}else{Element::Empty}}
        {if timestamps.is_empty(){caption("No independent signature timestamp is present.")}else{stack_panel().spacing(8.0).children(timestamps.iter().map(timestamp_report).collect::<Vec<_>>()).into_element()}}
        Expander{AutomationProperties.name:Some("Certificate details".into()),header:expander_heading("Certificate details","certificate"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
            StackPanel{spacing:8.0,margin:(0.0,8.0),
                {detail("Issuer",text(certificate,"issuer"))}
                {detail("Serial number",text(certificate,"serialNumber"))}
                {detail("SHA-256 fingerprint",fingerprint(&text(certificate,"sha256Fingerprint")))}
                {detail("Signature algorithm",text(signer,"signatureAlgorithm"))}
            }
        }
    }}
}
fn timestamp_report(timestamp: &Value) -> Element {
    rsx! {StackPanel{spacing:6.0,
        {detail("Trusted timestamp",state_label(timestamp["status"].as_str().unwrap_or("notChecked")))}
        {if let Some(time)=timestamp["generatedTime"].as_str(){caption(format!("Authority time · {time}"))}else{Element::Empty}}
        {check("Timestamp binding",&timestamp["binding"])}
        {check("Timestamp signature",&timestamp["integrity"])}
        {if timestamp["revocation"].is_object(){check("Timestamp authority revocation",&timestamp["revocation"])}else{Element::Empty}}
        {if timestamp["trust"].is_object(){caption(text(&timestamp["trust"],"message"))}else{Element::Empty}}
    }}
}
fn fingerprint(value: &str) -> String {
    value
        .as_bytes()
        .chunks(4)
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}
fn verification(report: &Value, available: bool) -> Element {
    if !report.is_object() {
        return caption("Verify an existing PDF to inspect its signatures, certificate chains, revocation evidence and later revisions.");
    }
    let signatures = items(&report["signatures"]);
    rsx! {StackPanel{spacing:12.0,
        {icon_heading("Verification","shield")}
        {caption(if signatures.is_empty(){"No active signature dictionaries were found in this PDF.".into()}else{format!("{} signature{} inspected",signatures.len(),if signatures.len()==1{""}else{"s"})})}
        {stack_panel().spacing(10.0).children(signatures.iter().enumerate().map(|(index,signature)| {
            let title=signature["fieldName"].as_str().filter(|s|!s.is_empty()).map(str::to_owned).unwrap_or_else(||format!("Signature {}",index+1));
            rsx! {Expander{name:format!("certificate-signature-report-{index}"),AutomationProperties.name:Some(title.clone()),header:expander_heading(title.clone(),"certificate"),is_expanded:index+1==signatures.len(),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
                StackPanel{spacing:12.0,margin:(0.0,10.0),
                    {detail("Document coverage",if flag(signature,"coversCurrentDocument"){"Covers the current document revision".into()}else{format!("Earlier revision · {} bytes were added later",signature["laterRevisionBytes"].as_u64().unwrap_or(0))})}
                    {check("PDF byte ranges",&signature["byteRangeIntegrity"])}
                    {stack_panel().spacing(16.0).children(items(&signature["cms"]["signers"]).iter().enumerate().map(|(i,s)|signer_report(s,i)).collect::<Vec<_>>()).into_element()}
                    {if signature["timestamp"].is_object(){timestamp_report(&signature["timestamp"])}else{Element::Empty}}
                }
            }}
        }).collect::<Vec<_>>()).into_element()}
        {caption(text(&report["modificationPolicy"],"message"))}
        {panel_button("cert-report-export","Save verification report","export",available,false,||command("cert-report-export"))}
    }}
}

pub fn panel(state: &UiSnapshot) -> Element {
    let tools = &state.document_tools;
    let certificates = &tools["certificates"];
    let draft = &tools["draft"];
    let available = !state.busy && !flag(certificates, "busy");
    let loaded = flag(certificates, "hasIdentity");
    let identity = &certificates["identity"];
    let certificate = &identity["certificate"];
    let pending = &tools["pendingIdentity"];
    let has_pending = pending.is_object();
    let roots = items(&certificates["trustedRoots"]);
    let evidence = &certificates["evidence"];
    let has_evidence = evidence["bytes"].as_u64().unwrap_or(0) > 0;
    let has_source = flag(tools, "available");
    let algorithm = match identity["algorithm"].as_str().unwrap_or_default() {
        "rsaSha256" => "RSA · SHA-256",
        "ecdsaP256Sha256" => "P-256 · SHA-256",
        "ecdsaP384Sha384" => "P-384 · SHA-384",
        _ => "Certificate identity",
    };
    let secret_key = format!(
        "certificate-password-{}",
        tools["secretEpoch"].as_u64().unwrap_or(0)
    );
    rsx! {StackPanel{spacing:16.0,
        {icon_heading("Certificates & signatures","certificate")}
        {caption("Sign a PDF with your local certificate, or verify signatures already in a document.")}
        {if loaded {rsx!{StackPanel{spacing:6.0,
            {heading(text(certificate,"subject"))}
            {caption(algorithm)}
            {caption(format!("Valid until {} UTC",date(certificate["validUntilUnix"].as_u64())))}
            {caption("Identity is available for this session. Removing it clears the worker's private key.")}
        }}}else{caption("Choose a .p12/.pfx identity, or a PEM bundle containing a PKCS#8 private key and certificate chain.")}}
        {action_grid([
            panel_button("cert-import",if loaded{"Replace identity"}else{"Choose identity"},"certificate",available,false,||command("cert-import")),
            if loaded||has_pending{panel_button("cert-clear","Remove identity","delete",available,false,||command("cert-clear"))}else{Element::Empty},
        ],2)}
        {if has_pending {rsx!{StackPanel{spacing:8.0,
            {caption(format!("Selected · {}",text(pending,"name")))}
            {caption("Identity password")}
            {text_box().key(secret_key).name("certificate-identity-password").automation_properties_name(Some("Identity password".into()))
                .password_char('\u{25cf}').text(String::new()).min_height(44.0).horizontal_alignment(HorizontalAlignment::Stretch).is_enabled(available)
                .on_changed(TextBox::text_property(),|value|dispatch(json!({"type":"cert-secret","key":"identity","value":value.as_deref().unwrap_or_default()}))).into_element()}
            {panel_button("cert-import-apply","Load identity","unlock",available,true,||command("cert-import-apply"))}
        }}}else{Element::Empty}}
        {action_grid([
            panel_button("cert-sign","Sign & save PDF","sign",available&&loaded&&!state.pages.is_empty(),true,||command("cert-sign")),
            panel_button("cert-verify","Verify signatures","shield",available&&has_source,false,||command("cert-verify")),
        ],2)}
        {if !text(certificates,"error").is_empty(){caption(text(certificates,"error"))}else{Element::Empty}}
        {if flag(certificates,"busy"){caption(format!("{}…",text(certificates,"operation")))}else{Element::Empty}}
        Expander{name:"certificate-signing-options",AutomationProperties.name:Some("Signing details".into()),header:expander_heading("Signing details","sign"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
            StackPanel{spacing:10.0,margin:(0.0,10.0),is_enabled:available,
                {input(draft,"Display name (optional)","certName")}
                {input(draft,"Reason (optional)","certReason")}
                {input(draft,"Location (optional)","certLocation")}
                {caption("A certificate signature protects PDF bytes. A drawn signature appearance can be added in Annotate before signing.")}
            }
        }
        Expander{name:"certificate-trust",AutomationProperties.name:Some("Trusted certificates".into()),header:expander_heading(format!("Trusted certificates · {}",roots.len()),"shield"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
            StackPanel{spacing:10.0,margin:(0.0,10.0),
                {caption("Only certificates you add here are trust anchors. Certificates found inside a PDF are used to build a chain and are not automatically trusted.")}
                {panel_button("cert-trust-import","Add trusted certificate","certificate",available,false,||command("cert-trust-import"))}
                {stack_panel().spacing(12.0).children(roots.iter().map(|root|{
                    let id=text(root,"sha256Fingerprint");let action_id=id.clone();
                    rsx!{StackPanel{spacing:6.0,
                        {heading(text(root,"subject"))}
                        {caption(format!("SHA-256 · {}",fingerprint(&id)))}
                        {panel_button(format!("cert-trust-remove-{id}"),"Remove trust","delete",available,false,move||dispatch(json!({"type":"cert-trust-remove","fingerprint":action_id})))}
                    }}
                }).collect::<Vec<_>>()).into_element()}
            }
        }
        Expander{name:"certificate-validation-data",AutomationProperties.name:Some("Validation data".into()),header:expander_heading(format!("Validation data · {} OCSP · {} CRL",evidence["ocspResponses"].as_u64().unwrap_or(0),evidence["crls"].as_u64().unwrap_or(0)),"certificate"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
            StackPanel{spacing:10.0,margin:(0.0,10.0),
                {caption("Import issuer certificates and signed OCSP/CRL evidence. Evidence is checked against the signature, issuer and current verification time before it can be embedded.")}
                {action_grid([
                    panel_button("cert-evidence-import","Import evidence","import",available,false,||command("cert-evidence-import")),
                    panel_button("cert-evidence-clear","Clear evidence","delete",available&&has_evidence,false,||command("cert-evidence-clear")),
                ],2)}
                {caption(format!("{} issuer certificates · {} KiB in this session",evidence["certificates"].as_u64().unwrap_or(0),evidence["bytes"].as_u64().unwrap_or(0).div_ceil(1024)))}
                {panel_button("cert-embed-evidence","Embed verified data & save","save-project",available&&has_source&&has_evidence,false,||command("cert-embed-evidence"))}
                {caption("An embedded validation store is reported separately from signature trust and archival conformance.")}
            }
        }
        Expander{name:"certificate-services",AutomationProperties.name:Some("Timestamp & revocation services".into()),header:expander_heading("Timestamp & revocation services","certificate"),horizontal_alignment:HorizontalAlignment::Stretch,horizontal_content_alignment:HorizontalAlignment::Stretch,
            StackPanel{spacing:10.0,margin:(0.0,10.0),is_enabled:available,
                {input(draft,"Timestamp authority URL (optional)","tsaUrl")}
                {caption("When set, Sign & save requests a nonce-bound signature timestamp. Add the authority's trusted root first. The service must accept browser CORS requests.")}
                {panel_button("cert-document-timestamp","Timestamp document & save","certificate",available&&has_source&&!text(draft,"tsaUrl").trim().is_empty(),false,||command("cert-document-timestamp"))}
                {input(draft,"OCSP responder URL (optional)","ocspUrl")}
                {panel_button("cert-ocsp-fetch","Check identity revocation","refresh",available&&loaded&&!text(draft,"ocspUrl").trim().is_empty(),false,||command("cert-ocsp-fetch"))}
                {if certificates["lastOcsp"].is_object(){check("Latest OCSP response",&certificates["lastOcsp"])}else{Element::Empty}}
            }
        }
        {verification(&certificates["verification"],available)}
    }}
}
