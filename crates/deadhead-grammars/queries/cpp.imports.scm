; C linkage. An `#include` splices a header's declarations into the including file. A
; quoted one resolves relative to its directory, an angle-bracket one off the include path,
; and a system header outside the corpus names nothing. Node types match tree-sitter-cpp.

(preproc_include path: [(string_literal) (system_lib_string)] @include.path)
