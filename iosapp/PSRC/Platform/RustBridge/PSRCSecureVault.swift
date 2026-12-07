import Foundation
import Security
import OSLog

/// 授权与主机密钥只进入此平台存储端口，普通设置保存引用。
struct PSRCSecureVault: Sendable {
    private static let logger = Logger(subsystem: "com.xuasir.psrcc", category: "SecureStorage")
    let service: String
    init(service: String = "com.xuasir.psrc.credentials") { self.service = service }

    func read(_ key: String) throws -> Data? {
        var result: CFTypeRef?
        let status = SecItemCopyMatching([
            kSecClass: kSecClassGenericPassword, kSecAttrService: service,
            kSecAttrAccount: key, kSecReturnData: true, kSecMatchLimit: kSecMatchLimitOne
        ] as CFDictionary, &result)
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess else { Self.logger.error("operation=read status=\(status)"); throw PSRCBridgeError.secureStorage }
        return result as? Data
    }
    func write(_ data: Data, key: String) throws {
        let query = [kSecClass: kSecClassGenericPassword, kSecAttrService: service, kSecAttrAccount: key] as CFDictionary
        let status = SecItemUpdate(query, [kSecValueData: data] as CFDictionary)
        if status == errSecItemNotFound {
            let added = SecItemAdd([
                kSecClass: kSecClassGenericPassword, kSecAttrService: service, kSecAttrAccount: key,
                kSecValueData: data, kSecAttrAccessible: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
            ] as CFDictionary, nil)
            guard added == errSecSuccess else { Self.logger.error("operation=add status=\(added)"); throw PSRCBridgeError.secureStorage }
        } else if status != errSecSuccess { Self.logger.error("operation=update status=\(status)"); throw PSRCBridgeError.secureStorage }
    }
    func delete(_ key: String) throws {
        let status = SecItemDelete([kSecClass: kSecClassGenericPassword, kSecAttrService: service, kSecAttrAccount: key] as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else { throw PSRCBridgeError.secureStorage }
    }
}
