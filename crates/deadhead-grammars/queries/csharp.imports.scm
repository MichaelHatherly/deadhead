; C# linkage. A namespace names no file or directory: a file sees the types of the namespace
; it declares, of the namespaces enclosing it, and of each namespace a `using` opens.
; @namespace marks a namespace's extent and @namespace.name its name. A file-scoped
; `namespace A.B;` precedes every type in its file, so its extent is the whole file. @import
; marks a `using` and @import.from the namespace it opens; @import.global marks a
; `global using`, which opens it in every file. An alias, `using IO = System.IO;`, opens
; nothing. @module marks a type body a namespace so its members are top-level symbols, the
; granularity a private method's dead-code check needs.

(namespace_declaration name: (_) @namespace.name) @namespace
(compilation_unit (file_scoped_namespace_declaration name: (_) @namespace.name)) @namespace

(using_directive !name [(identifier) (qualified_name)] @import.from) @import
(using_directive "global" @import.global)

[(class_declaration name: (identifier) @module.name)
 (struct_declaration name: (identifier) @module.name)
 (record_declaration name: (identifier) @module.name)
 (interface_declaration name: (identifier) @module.name)] @module

; --- Entry points ---
; The runtime calls `Main`. An attribute hands its method or type to a framework that calls
; it by registration: a test runner, a serializer, a web host. The attributes that only
; annotate ordinary code are excluded. `[Name]` names the class `NameAttribute`, which no
; reference spells, so an attribute class is a root.
(method_declaration name: (identifier) @external_root (#eq? @external_root "Main"))
([(method_declaration
   (attribute_list
     (attribute name: [(identifier) @_attribute (qualified_name name: (identifier) @_attribute)]))
   name: (identifier) @external_root)
  (class_declaration
   (attribute_list
     (attribute name: [(identifier) @_attribute (qualified_name name: (identifier) @_attribute)]))
   name: (identifier) @external_root)]
  (#not-any-of? @_attribute
    "Obsolete" "ObsoleteAttribute" "MethodImpl" "Conditional" "Pure" "DebuggerStepThrough"
    "DebuggerHidden" "DebuggerNonUserCode" "DebuggerDisplay" "SuppressMessage"
    "ExcludeFromCodeCoverage" "DoesNotReturn" "MemberNotNull" "MemberNotNullWhen"
    "Serializable" "StructLayout" "CompilerGenerated" "GeneratedCode" "SkipLocalsInit"))
(class_declaration name: (identifier) @external_root (#match? @external_root "Attribute$"))
; A call reaches an extension method through a value, `x.F()`, never naming its class.
((class_declaration
   name: (identifier) @external_root
   body: (declaration_list
     (method_declaration parameters: (parameter_list . (parameter (modifier) @_this)))))
  (#eq? @_this "this"))
