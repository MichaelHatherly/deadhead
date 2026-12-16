; Swift linkage. Every file of a module sees the others' top-level declarations without an
; import; the linkage reads a SwiftPM target's module from its path. @import marks an
; `import` and @import.from the module it opens, @import.testable a `@testable` one that
; opens the module's internal declarations too. @module marks a type body or extension a
; namespace so its members are top-level symbols, the granularity a private method's
; dead-code check needs, and an extension of a type shares its members' namespace.

(import_declaration (identifier) @import.from) @import
(import_declaration
  (modifiers (attribute (user_type (type_identifier) @import.testable)))
  (#eq? @import.testable "testable"))

[(class_declaration name: (_) @module.name)
 (protocol_declaration name: (_) @module.name)] @module

; --- Entry points ---
; `@main` hands a type to the runtime. An attribute hands its declaration to a framework that
; calls it by registration: Objective-C dispatch, Interface Builder, a test runner. The
; attributes that only annotate ordinary code are excluded.
([(class_declaration (modifiers (attribute (user_type (type_identifier) @_attribute)))
   name: (type_identifier) @external_root)
  (class_declaration (attribute (user_type (type_identifier) @_attribute))
   name: (type_identifier) @external_root)
  (function_declaration (modifiers (attribute (user_type (type_identifier) @_attribute)))
   "func" . (simple_identifier) @external_root)
  (property_declaration (modifiers (attribute (user_type (type_identifier) @_attribute)))
   name: (pattern bound_identifier: (simple_identifier) @external_root))]
  (#not-any-of? @_attribute
    "available" "discardableResult" "inlinable" "inline" "usableFromInline" "MainActor"
    "Sendable" "frozen" "warn_unqualified_access" "preconcurrency" "nonobjc"
    "backDeployed" "_disfavoredOverload" "_spi"))

; SwiftPM reads a manifest's `let package = Package(...)`.
(source_file
  (property_declaration
    name: (pattern bound_identifier: (simple_identifier) @external_root)
    value: (call_expression . (simple_identifier) @_type))
  (#eq? @external_root "package")
  (#eq? @_type "Package"))

; XCTest finds each test case class at run time, a subclass of `XCTestCase` or of a base
; named for it, and Codable synthesis reads a type's `CodingKeys` by name.
((class_declaration
   name: (type_identifier) @external_root
   (inheritance_specifier inherits_from: (user_type (type_identifier) @_base)))
  (#match? @_base "TestCase$"))
((class_declaration name: (type_identifier) @external_root)
  (#eq? @external_root "CodingKeys"))
