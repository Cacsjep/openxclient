//! The names Milestone gives the fields of its logs, in every language it writes them in. The
//! log server stores the field names (and whether access was granted) in the language of the
//! server, so the same field is "Description" on one system and "Beschreibung" on the next.
//! Here everything is brought back to the English names, which the rest of the service and the
//! page work with. The texts are those of XProtect 2026 R2 (VideoOS.Common.ServerLog).

/// The English name of a field, and what other languages call it.
const FIELDS: &[(&str, &[&str])] = &[
    ("Access granted", &["Adgang givet", "Zutritt gewährt", "Acceso concedido", "Accès accordé", "Accesso concesso", "アクセスを許可済み", "액세스 승인됨", "Acesso concedido", "Доступ разрешен", "Åtkomst beviljad", "Erişime izin verildi", "已授予访问权限", "已授予存取權限"]),
    ("Audit type", &["Kontroltype", "Audit-Art", "Tipo de auditoría", "Type d'audit", "Tipo di verifica", "監査の種類", "감사 유형", "Tipo de auditoria", "Тип аудита", "Granskningstyp", "Denetim türü", "审核类型", "稽核類型"]),
    ("Correlation ID", &[]),
    ("Description", &["Beskrivelse", "Beschreibung", "Descripción", "Descrizione", "説明", "설명", "Descrição", "Описание", "Beskrivning", "Açıklama", "说明", "說明"]),
    ("Event type", &["Hændelsestype", "Ereignistyp", "Tipo de evento", "Type d'événement", "Tipo di evento", "イベントタイプ", "이벤트 유형", "Тип событий", "Händelsetyp", "Olay türü", "事件类型", "事件類型"]),
    ("Event type ID", &["Id for hændelsestype", "Ereignistyp-ID", "ID de tipo de evento", "ID du type d'événement", "ID tipo evento", "イベントタイプID", "이벤트 유형 ID", "ID do tipo de evento", "Номер типа события", "Händelsetyp-ID", "Olay tipi kimliği", "事件类型 ID", "事件類型 ID"]),
    ("Generator ID", &["Generator-id", "Generator-ID", "ID de generador", "ID générateur", "ID generatore", "生成プログラムID", "생성기 ID", "ID do gerador", "Номер генератора", "Oluşturan Kimliği", "发生器 ID", "產生器 ID"]),
    ("Generator name", &["Generatornavn", "Generatorname", "Nombre de generador", "Nom du générateur", "Nome generatore", "生成プログラム名", "생성기 이름", "Nome do gerador", "Имя генератора", "Generatornamn", "Oluşturanın adı", "发生器名称", "產生器名稱"]),
    ("Generator type", &["Generatortype", "Generatortyp", "Tipo de generador", "Type de générateur", "Tipo generatore", "生成プログラムタイプ", "생성기 유형", "Tipo de gerador", "Тип генератора", "Oluşturan tipi", "发生器类型", "產生器類型"]),
    ("Location IP address", &["IP-adresse for placering", "Standort-IP-Adresse", "Dirección IP de la ubicación", "Adresse IP de l'emplacement", "Indirizzo IP di ubicazione", "ロケーションIPアドレス", "위치 IP 주소", "Localização do endereço IP", "IP-адрес местонахождения", "Positions-IP-adress", "Lokasyon IP adresi", "位置 IP 地址", "位置 IP 位址"]),
    ("Log entry ID", &["Logpost-id", "Protokolleintrags-ID", "ID de entrada de registro", "ID d'entrée du journal", "ID voce registro", "ログエントリID", "로그 항목 ID", "Identificador da inserção do registro", "Идентификатор записи в журнале", "Loggpost-ID", "Günlük girişi kimliği", "日志条目 ID", "記錄項目 ID"]),
    ("Log type", &["Logtype", "Protokolltyp", "Tipo de registro", "Type de journaux", "Tipo di registro", "ログタイプ", "로그 유형", "Тип журнала", "Loggtyp", "Günlük tipi", "日志类型", "記錄類型"]),
    ("Resource ID", &["Ressource-ID", "Ressourcen-ID", "ID de recurso", "ID de ressource", "ID risorsa", "リソースID", "리소스 ID", "ID ресурса", "Resurs-ID", "Kaynak kimliği", "资源ID", "資源ID"]),
    ("Resource location", &["Placering for ressource", "Ressourcenstandort", "Ubicación de recursos", "Emplacement de la ressource", "Ubicazione risorsa", "リソースのロケーション", "리소스 위치", "Localização do recurso", "Местоположение ресурса", "Resursposition", "Kaynak lokasyonu", "资源位置", "資源位置"]),
    ("Resource name", &["Navn på ressource", "Ressourcenname", "Nombre de recurso", "Nom de la ressource", "Nome risorsa", "リソース名", "리소스 이름", "Nome do recurso", "Имя ресурса", "Resursnamn", "Kaynak adı", "资源名称", "資源名稱"]),
    ("Resource type", &["Ressourcetype", "Ressourcentyp", "Tipo de recurso", "Type de ressource", "Tipo risorsa", "リソースタイプ", "리소스 유형", "Тип ресурса", "Resurstyp", "Kaynak tipi", "资源类型", "資源類型"]),
    ("Rule name", &["Regelnavn", "Regelname", "Nombre de regla", "Nom de la règle", "Nome regola", "ルール名", "규칙 이름", "Nome da regra", "Имя правила", "Regelnamn", "Kural adı", "规则名称", "規則名稱"]),
    ("Service name", &["Tjenestenavn", "Dienstname", "Nombre de servicio", "Nom du service", "Nome servizio", "サービス名", "서비스 이름", "Nome do serviço", "Имя службы", "Tjänstnamn", "Hizmet adı", "服务名称", "服務名稱"]),
    ("Source type", &["Kildetype", "Quelltyp", "Tipo de fuente", "Type de source", "Tipo sorgente", "ソースタイプ", "소스 유형", "Tipo de fonte", "Тип источника", "Källtyp", "Kaynak türü", "来源类型", "來源類型"]),
    ("User name", &["Brugernavn", "Benutzername", "Nombre de usuario", "Nom d'utilisateur", "Nome utente", "ユーザー名", "사용자 이름", "Nome de usuário", "Имя пользователя", "Användarnamn", "Kullanıcı adı", "用户名", "使用者名稱"]),
];

/// Whether access was granted: the English value, and what other languages write.
const ACCESS: &[(&str, &[&str])] = &[
    ("Default", &["Standard", "Por defecto", "Par défaut", "Predefinito", "デフォルト", "기본값", "Padrão", "По умолчанию", "Varsayılan", "默认", "預設"]),
    ("Denied", &["Nægtet", "Verweigert", "Denegado", "Refusé", "Negato", "拒否", "거부됨", "Recusado", "Отклонено", "Avvisad", "Reddedildi", "已拒绝", "已遭拒"]),
    ("Granted", &["Tildelt", "Gewährt", "Otorgado", "Autorisé", "Concesso", "付与済み", "승인됨", "Concedido", "Выдано", "Godkänd", "Onay Verildi", "准许", "已授與"]),
];

pub const ACCESS_FIELD: &str = "Access granted";

fn to_english<'a>(table: &'static [(&'static str, &'static [&'static str])], text: &'a str) -> &'a str {
    table.iter().find(|(_, others)| others.contains(&text)).map(|(english, _)| *english).unwrap_or(text)
}

/// The English name of a field. A name that is not known stays as it is.
pub fn english(field: &str) -> &str {
    to_english(FIELDS, field)
}

/// The English word for "granted", "denied" or "default" in another language.
pub fn access_english(value: &str) -> &str {
    to_english(ACCESS, value)
}

/// The English word and what every other language writes for it: a server is asked for all of
/// them, since its language is not known.
pub fn access_variants(english: &str) -> Vec<String> {
    let mut all = vec![english.to_string()];
    if let Some((_, others)) = ACCESS.iter().find(|(e, _)| *e == english) {
        all.extend(others.iter().map(|o| o.to_string()));
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_other_languages_become_english() {
        assert_eq!(english("Beschreibung"), "Description");
        assert_eq!(english("Benutzername"), "User name");
        assert_eq!(english("Description"), "Description");
        assert_eq!(english("something else"), "something else");
        assert_eq!(access_english("Verweigert"), "Denied");
        assert!(access_variants("Denied").contains(&"Verweigert".to_string()));
        assert_eq!(access_variants("other"), vec!["other".to_string()]);
    }

    #[test]
    fn no_name_stands_for_two_fields() {
        for table in [FIELDS, ACCESS] {
            let mut seen = std::collections::HashMap::new();
            for (english, others) in table {
                for other in others.iter() {
                    assert!(!table.iter().any(|(e, _)| e == other), "{other} is also an English name");
                    assert!(seen.insert(*other, *english).is_none_or(|before| before == *english), "{other} stands for two fields");
                }
            }
        }
    }
}
