//! deadhead's analysis: parsing to findings, independent of grammars, git and Lua.

mod analyze;
mod back_edge;
mod baseline;
mod bindings;
mod candidates;
mod clones;
mod cohesion;
mod community;
mod config;
mod config_toml;
mod corpus;
mod corpus_cx;
mod corpus_graph;
mod cpp_lookup;
mod dependency_cycle;
mod diff;
mod digest;
mod digest_cache;
mod distant_definition;
mod divisible_package;
mod elixir_directives;
mod file_graph;
mod file_query;
mod first_seen;
mod flags;
mod flat_tree;
mod fragments;
mod gate;
mod generated;
mod gitattributes;
mod graph_edges;
mod hub;
mod ignore;
mod incoherent_package;
mod libraries;
mod linkage;
mod mermaid;
mod metric_docs;
mod metrics;
mod namespaces;
mod naturalness;
mod pattern_tests;
mod patterns;
mod placement;
mod predicates;
mod profile;
mod query_index;
mod reference_cache;
mod reimplementation;
mod render;
mod report;
mod resolution;
mod rules;
mod scattered;
mod scope;
mod scoring;
mod scripts;
mod split_audience;
mod suppress;
mod test_paths;
mod tsconfig;
mod union_find;
mod units;
mod unreferenced;

pub use analyze::{
    Analysis, AnalyzeError, AnalyzeRequest, AnalyzeWarning, ConfigChoice, DigestSource,
    PreparedScan, ScanInputs, analyze, prepare_scan,
};
pub use back_edge::{
    BACK_EDGE_EDGE_CAP, BACK_EDGE_MIN_MAJOR, BackEdge, MIN_BACK_EDGE_PAIRS, cluster_back_edge,
};
pub use baseline::{Baseline, BaselinePartial, MIN_RANK_SAMPLES, Ranking, Withheld, WithheldRank};
pub use bindings::{
    DefKind, Definition, HOISTED_KINDS, Namespace, Reference, ScopeCaptures, ScopeEntry,
    ScopesQuery,
};
pub use candidates::{Binding, FileCandidates, ScopedVisible, Seen};
pub use clones::{
    BandedScan, BandedSide, CloneUnit, DEFAULT_MIN_SIZE, DEFAULT_RADIUS_FACTOR, DEFAULT_THRESHOLD,
    ExactClones, Histogram, LCS_CAP, ModulePlacement, NearClones, NearSettings, PairCache,
    SubtreeHashes, anchor_floor, clone_distance, clone_similarity, clone_units, cluster_duplicates,
    cluster_near_duplicates, lcs_length, multiset_overlap, pair_similarity, rank_clones,
    sorted_prefix, unit_floor, unit_subtrees,
};
pub use cohesion::{
    CohesionFloor, LowCohesion, MIN_COHESION_FILES, MIN_COHESION_UNITS, cluster_low_cohesion,
};
pub use community::communities;
pub use config::{
    BandPair, CloneThresholds, Config, ConfigError, ConfigSources, ConfigWarning, DEFAULT_CUT,
    DEFAULT_REIMPL_THRESHOLD, IgnoredConfig, LanguageBands, LanguageSpec, Loaded, Overrides,
    RELATIONAL_BANDS, RelationalBands, TOGGLEABLE_RELATIONAL, discover_config, global_config_path,
    resolve_profiles, resolve_rules, xdg_config_path,
};
pub use corpus::{Corpus, CorpusError, CorpusWalk, LeftOut, left_out, relative_slashed};
pub use corpus_cx::{CorpusCache, CorpusCx, CorpusPass};
pub use corpus_graph::{
    Adjacency, CORPUS_UBIQUITY, CORPUS_UBIQUITY_FLOOR, CorpusGraph, CorpusUnit, build_corpus_graph,
    build_corpus_graph_within, components, fold_edges,
};
pub use dependency_cycle::{
    CYCLE_LOCATIONS_MAX, DependencyCycle, MIN_CYCLE_COMPONENTS, cluster_dependency_cycles,
    strong_components,
};
pub use diff::{
    BaseCorpus, ChangedRanges, IgnoredPaths, LineRange, Repository, RepositoryError,
    coalesce_lines, in_ranges, intersects,
};
pub use digest::{
    CompiledLanguage, DigestDecodeError, DigestError, DigestKey, FileDigest, QueryCache, ScanRules,
    StoredSource, decode_digest, digest_file, digest_reference, encode_digest,
};
pub use digest_cache::{
    CacheInfo, CacheNote, CacheStats, DIGEST_CACHE_MAX_BYTES, DIGEST_FORMAT, DIGEST_MAGIC,
    DigestCache, cache_subdir, put_str,
};
pub use distant_definition::{
    DistantDefinition, MIN_DISTANT_DEFINITION_DEFS, cluster_distant_definition,
};
pub use divisible_package::{
    ChildGraph, DIRECTORY_UBIQUITY, DirectoryReading, DivisiblePackage, FolderCandidate,
    MAX_SOLE_FOLDER, MIN_DIVISIBLE_DIRS, MIN_DIVISIBLE_GROUP, MIN_DIVISIBLE_LINKED,
    MIN_DIVISIBLE_NODES, MIN_DIVISIBLE_PLACED, MODULE_ROOT_FILES, child_graph,
    cluster_divisible_packages, movable_children, read_divisible,
};
pub use file_graph::{EDGE_NAMES_MAX, FileEdge, FileGraph, ModuleGraph, build_file_graph};
pub use first_seen::first_seen_id;
pub use flags::broad_catches;
pub use flat_tree::{Children, FlatColumns, FlatTree, NodeId, ParsedFile};
pub use fragments::{ExpandedQuery, Fragment, collect_fragments, expand_fragments};
pub use gate::{
    FLOOR_HOMES, FloorHome, FloorKey, RootedPaths, errors, fkey, floor_home, floor_keys,
    high_floor, ratchet,
};
pub use generated::{DEFAULT_MAX_FILE_BYTES, MARKER_LINES, SkipReason, SkippedFile, SourceLimits};
pub use graph_edges::{
    COHESION_UBIQUITY, NestedSpans, UnitLookup, binding_groups, binding_reference_edges,
    callees_by_unit,
};
pub use hub::{Hub, MIN_AUDIENCE_CONSUMERS, MIN_HUB_CORPUS_FILES, cluster_hub};
pub use ignore::{IgnoreError, IgnoreSet};
pub use incoherent_package::{
    IncoherentPackage, MIN_INCOHERENT_DIRS, MIN_INCOHERENT_UNITS, cluster_incoherent_packages,
};
pub use libraries::{
    CROSS_BANDS, DEFAULT_LIBRARY_GATE_COVERAGE, DEFAULT_LIBRARY_THRESHOLD, EmptyLibrary,
    IndexOptions, LIBRARY_EVIDENCE_MAX, Library, LibraryDuplicates, LibraryError, LibraryGrain,
    LibraryIndices, LibraryNearDuplicates, RefAnchor, ReferenceIndex, ScannedCorpus,
    cluster_library_duplicates, cluster_library_near_duplicates, reference_index,
    reference_indices,
};
pub use linkage::{
    CorpusDef, CorpusPaths, ImportStatement, LINKAGES, Linkage, LinkageCaptures, LinkageFlag,
    LinkageModel, ModuleAccess, ModuleRegion, SpliceTarget, Visibility, Visible, file_symbols,
    is_symbol_kind, is_type_kind, linkage, module_path_of, posix_dirname, reference_name,
    resolved_targets, to_posix,
};
pub use mermaid::{
    EdgeDelta, Focus, Granularity, GraphKind, GraphRequest, GraphViewError, MERMAID_MAX_EDGES,
    MERMAID_MAX_TEXT_SIZE, PathEdges, RenderLoad, UnitDelta, UnitEdges, UnitKey, apply_renames,
    change_deltas, change_file, change_unit, edges_by_path, mermaid, mermaid_clones,
    mermaid_coupling, mermaid_digests, mermaid_reachability, mmd_label, reference_edges_by_key,
    render_load, unit_deltas, unit_digests, unit_renames,
};
pub use metric_docs::{METRIC_DOCS, metric_doc, value_meaning};
pub use metrics::{
    NPATH_CAP, boolean_complexity, cognitive_complexity, cognitive_complexity_lines, cyclomatic,
    deepest_nesting_line, fan_out, function_length, has_control, local_count, nesting_depth, npath,
    parameter_count, return_count, severity,
};
pub use naturalness::{
    CACHE_LAMBDA, LAPLACE_ALPHA, MIN_CORPUS_TOKENS, MIN_UNIT_TOKENS, NGramModel, NaturalnessCache,
    TokenTable, Unnatural, UnnaturalReading, cluster_unnatural, interpolated_cross_entropy,
    token_stream,
};
pub use pattern_tests::{FailureKind, PatternTestFailure, PatternTests, check_patterns};
pub use patterns::{
    DEFAULT_PATTERNS_DIR, PatternBucket, PatternCx, PatternIndex, PatternKind, PatternQuery,
    PatternRule, PatternSource, PatternSpec, build_pattern_queries, check_declared_rules,
    compile_pattern_query, index_patterns, pattern_count, pattern_dirs, unmatched_patterns,
};
pub use placement::{
    MIN_MISPLACED_FILES, MIN_MISPLACED_REFS, Misplaced, Reading, cluster_misplaced,
};
pub use predicates::{
    Declined, FileRun, MatchTest, NATIVE_PREDICATES, Predicate, PredicateArg, PredicateCx,
    PredicateError, PredicateRegistry,
};
pub use profile::{GrammarSource, LanguageProfile, Profiles, path_extension};
pub use query_index::{Concept, ConceptName, ConceptQuery, QueryIndex, QueryIndexError, Unit};
pub use reference_cache::{
    DecodeError, REFERENCE_FORMAT, REFERENCE_MAGIC, REFERENCE_MAX_AGE, REFERENCE_SWEEP_INTERVAL,
    REFERENCE_SWEEP_STAMP, ReferenceCache, decode_index, encode_index, load_reference,
    reference_key, store_reference, sweep_references,
};
pub use reimplementation::{
    MIN_SHARED_RARE, REIMPL_SIZE_RATIO, ReimplUnit, Reimplementations, Vocabulary,
    cluster_reimplementations, rare_df_cap, reimpl_candidates, reimpl_score, reimpl_units,
    subtokens,
};
pub use render::{
    closing_notes, github_annotations, plural, score_suffix, text_report, unaccepted_note,
};
pub use report::{
    Band, Finding, FindingKind, Findings, Location, SCHEMA_VERSION, Scan, findings_for,
};
pub use resolution::{
    CorpusReference, DeclaredLinkage, ResolvedLinkage, SymbolTable, UnboundRef, consumer_sets,
    corpus_references, corpus_symbols, corpus_visibility, public_surface, resolve_linkage,
    unbound_references, visible_defs,
};
pub use rules::{
    BUILTIN_RULES, BuiltinRule, FileMeasures, Measure, OPTIONAL_RULES, RELATIONAL_METRICS, Rule,
    RuleCx, RuleError, RuleKind, RuleSet, UnitScope, applies, builtin_rules, measure_file,
    metric_names, relational, rules_of_kind,
};
pub use scattered::{MIN_SCATTERED_FILES, MIN_SCATTERED_UNITS, Scattered, cluster_scattered};
pub use scoring::{
    Ranked, Scored, directory_findings, fires, rank_floor, scored_findings, two_scores,
};
pub use scripts::{
    Hosted, MIN_PASS_READINGS, PassReading, PassSite, ScriptHost, ScriptNote, ScriptNoteKind,
    ScriptPass, ScriptPasses, ScriptPredicates, ScriptRules, ScriptSpec, ScriptStage, ScriptedPass,
    pass_names, script_passes, script_predicates, script_rules,
};
pub use split_audience::{
    AUDIENCE_CONSUMERS_MAX, FileAudience, MIN_AUDIENCE_DEFS, MIN_AUDIENCE_FILES,
    MIN_AUDIENCE_UNITS, MIN_SPLIT_CONSUMERS, MIN_SPLIT_GROUPS, SplitAudience, audience_components,
    cluster_split_audience,
};
pub use suppress::{
    Directive, DirectiveScope, SiteRule, Suppressions, UnknownMetric, directive_example,
    is_suppressed, line_of, parse_metrics, site_rule, site_rule_note, suppressions,
};
pub use test_paths::{TEST_PATHS, TestPath, is_test_path, test_files};
pub use units::{Callables, FileView, OwnNodes};
pub use unreferenced::{Unreferenced, cluster_unreferenced, reach_graph};
