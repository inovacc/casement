# The operator's architectural directive, 2026-11-21

Received in the Casement session as a file, kept here below the line, with the names of other applications replaced by bracketed terms. The operator said with it (translated): "There are things where the prompt diverges, some things, the names of the applications and so on. For the rest you already have the information on how it is. If you see a disagreement in names, use the ones you already have." Names as this repository holds them: "[job-search application]" is the earlier job-search application (the `jobs` domain), "[browser application]" is the earlier browser application (the `browser` domain), "[Instagram application]" is the earlier Instagram application, "platform.exe" is `casement.exe`.

---

Architectural Course Correction — Unified Multi-Process Application Platform

1. Objective

This instruction supplements and takes precedence over conflicting architectural decisions in the ongoing implementation process.

Do not restart the project or discard valid implementations. First, analyze the current state of the codebase, specifications, architecture, implementation plans, and backlog. Identify deviations from the architecture described below and recalculate the implementation roadmap accordingly.

The objective is to merge [job-search application], [Instagram application], and [browser application] into a single extensible desktop application powered by Tauri, Rust, and Lumi, without introducing a tightly coupled monolithic architecture.

2. Non-Negotiable Architectural Principles

The platform MUST be designed around:

- Strong Bounded Context isolation following Domain-Driven Design.
- Multi-process architecture.
- Parent-child process supervision.
- On-demand process spawning.
- Independent application lifecycle management.
- Reusable shared Rust crates.
- Explicit, versioned communication contracts.
- Centralized persistence orchestration.
- Domain-oriented modularity.
- Fault isolation and recovery.
- Future extensibility.
- Resource-conscious execution.
- Lumi as a cross-domain intelligent orchestrator.

These principles are architectural requirements, not optional recommendations.

3. Application Shell

The main Tauri application must operate as a lightweight Application Shell.

Its responsibilities include:

- Application launcher and application registry.
- Initial application grid.
- Browser-inspired tab management.
- Application workspace occupying approximately 80–85% of the available interface.
- Lumi's persistent right-hand conversational panel.
- Process supervision.
- IPC routing.
- Centralized persistence orchestration.
- Security and permission enforcement.
- Shared platform services.
- Application lifecycle management.

The Application Shell must not absorb domain-specific business logic.

The initial startup must not instantiate or initialize the heavy business logic of every registered application.

4. Strong Bounded Context Isolation

Each application must represent an independent Bounded Context.

Initial contexts:

- [job-search application] — Job Search and recruitment intelligence.
- [Instagram application] — Social media, editorial workflows, and content intelligence.
- [browser application] — Its existing, independently defined business domain.
- Future applications registered through the platform's extension mechanism.

Each Bounded Context must own its:

- Business rules.
- Domain models.
- Use cases.
- Domain-specific agents.
- Application services.
- Integration adapters.
- Internal workflows.
- Events and commands.
- Persistence contracts.
- Runtime configuration.
- Resource consumption policies.

No Bounded Context may directly consume the internal implementation of another Bounded Context.

Cross-domain communication must occur through explicit contracts, commands, events, or authorized platform services.

Avoid circular dependencies, shared mutable domain models, and direct cross-domain persistence access.

5. Multi-Process Runtime Architecture

Use a parent-child process architecture inspired by modern browsers.

The main application process acts as a Process Supervisor.

When an application is activated, its corresponding business runtime must be spawned as an independent operating-system process.

Prefer evaluating a self-spawning architecture in which the same executable can operate in different runtime modes using explicit command-line arguments.

Illustrative examples:

platform.exe --mode=shell
platform.exe --mode=worker --context=jobs
platform.exe --mode=worker --context=[instagram]
platform.exe --mode=worker --context=browser

If the same executable introduces significant limitations with Tauri, packaging, platform security, or binary size, evaluate dedicated worker binaries while preserving the architectural requirements.

Each business runtime must have:

- Its own PID.
- Its own address space.
- Independent initialization.
- Independent resource monitoring.
- An independent failure lifecycle.
- Explicit startup and shutdown protocols.
- No unnecessary graphical window.

Launching a worker must not initialize another Application Shell.

Do not confuse asynchronous Rust tasks, Tokio workers, threads, or dynamically loaded modules with independent operating-system processes.

6. Lazy Initialization

When the platform starts, only essential platform components should be initialized.

When a user selects [job-search application], [Instagram application], [browser application], or another registered application:

1. Resolve the application through the application registry.
2. Create or activate its workspace tab.
3. Request its runtime from the Process Supervisor.
4. Spawn the corresponding process if necessary.
5. Establish and authenticate the IPC channel.
6. Initialize the domain-specific business logic.
7. Restore relevant operational state.
8. Notify the interface that the runtime is ready.

Unused applications must not consume significant runtime resources.

Repeated activation must reuse an existing compatible runtime unless another instance is explicitly required.

7. Process Supervision and Resource Governance

Implement a robust Process Supervisor capable of:

- Spawning and terminating processes.
- Monitoring CPU and memory consumption.
- Tracking process health and heartbeats.
- Enforcing configurable resource limits.
- Detecting crashes and unresponsive workers.
- Graceful shutdown.
- Forced termination when necessary.
- Automatic restart.
- Exponential backoff.
- Crash-loop detection.
- Checkpoint restoration.
- Orphaned process cleanup.
- Runtime diagnostics.
- Controlled recovery.

For example, if a collector exceeds a configured critical memory threshold, the supervisor must be capable of terminating and restarting that collector without disrupting other applications.

Do not hardcode resource thresholds.

Evaluate operating-system mechanisms for enforcing limits rather than relying exclusively on periodic monitoring.

Process isolation alone must not be considered a complete security sandbox.

8. Separate UI and Runtime Lifecycles

An application tab and its business runtime are independent entities.

Closing a tab must not automatically terminate an active business process.

A runtime may remain operational when:

- A collection job is executing.
- A scheduled workflow is active.
- A background monitoring task is running.
- Lumi is executing an authorized task.
- Pending operations require completion.

A runtime may be suspended or terminated when idle, according to configurable lifecycle policies.

Support headless execution without requiring an application tab to be opened.

If execution must survive termination of the Application Shell itself, design an explicitly managed persistent supervisor or operating-system service rather than relying on accidental orphan processes.

9. Shared and Reusable Rust Crates

All genuinely reusable, domain-independent functionality must be extracted into shared Rust crates.

Potential shared capabilities include:

- Process supervision.
- IPC transport and protocols.
- Persistence abstractions.
- Authentication and authorization.
- Credential management.
- Cryptography.
- Scheduling.
- Event handling.
- Observability.
- Resource monitoring.
- WebView management.
- Browser automation abstractions.
- Agent communication.
- Configuration management.
- Application registry.
- Checkpointing and recovery.

An illustrative Cargo workspace structure:

workspace/
├── apps/
│   └── platform-shell/
├── domains/
│   ├── jobs/
│   ├── [instagram]/
│   └── browser/
├── runtimes/
│   └── application-worker/
├── crates/
│   ├── process-supervisor/
│   ├── ipc/
│   ├── persistence/
│   ├── application-registry/
│   ├── lifecycle/
│   ├── security/
│   ├── credentials/
│   ├── scheduler/
│   ├── observability/
│   ├── resource-governor/
│   └── lumi-sdk/
└── contracts/

This structure is illustrative. Adapt it to the existing repository instead of unnecessarily renaming or recreating valid components.

Shared crates must not become dumping grounds for unrelated functionality.

Domain-specific business logic must remain inside its corresponding Bounded Context.

Remember that shared crates provide compile-time code reuse. Stateful services requiring a single shared runtime instance must be exposed through explicit IPC or service contracts.

10. Centralized Persistence Orchestration

Preserve the architectural principle that the parent-controlled persistence layer is the exclusive owner of direct database read and write access.

Domain processes communicate with persistence through explicit, typed, authorized contracts.

Requirements:

- No unrestricted database access from child processes.
- No arbitrary SQL submitted by domain workers.
- Strong logical separation of domain data.
- Transaction management.
- Concurrency control.
- Schema migration management.
- Domain ownership enforcement.
- Auditing.
- Backpressure.
- Crash recovery.
- Idempotent operations where applicable.

Support independent domain databases or schemas where justified, while maintaining centralized persistence governance.

Prevent the persistence layer from becoming a repository of domain-specific business rules.

11. Inter-Process Communication

Establish a standardized, versioned IPC protocol connecting:

- Application Shell.
- Process Supervisor.
- Application runtimes.
- Persistence services.
- Lumi.
- Future platform extensions.

The protocol must support:

- Request-response communication.
- Asynchronous events.
- Command execution.
- Event subscriptions.
- Progress reporting.
- Streaming responses.
- Cancellation.
- Timeouts.
- Correlation identifiers.
- Authentication.
- Capability-based authorization.
- Structured error handling.
- Protocol negotiation.
- Backpressure.

Evaluate suitable local IPC technologies, including named pipes, Unix domain sockets, and authenticated local transports.

Avoid unnecessarily exposing IPC endpoints to external networks.

12. Lumi as a Cross-Domain Orchestrator

Lumi must remain a first-class, cross-cutting platform capability.

Lumi must not belong exclusively to [job-search application], [Instagram application], [browser application], or any future application.

Lumi must be capable of:

- Discovering registered applications.
- Discovering their exposed capabilities.
- Requesting application runtime initialization.
- Communicating through standardized contracts.
- Delegating tasks to domain-specific agents.
- Monitoring task execution.
- Receiving progress and results.
- Coordinating authorized cross-domain workflows.
- Operating independently of visible application tabs.
- Applying authorization and progressive trust policies.
- Requesting runtime shutdown when appropriate.

Lumi must not bypass domain invariants, security policies, or authorization requirements.

The unified platform must maintain a consistent user experience through Lumi while preserving strong domain isolation.

13. Future Extensibility

Design the platform so additional applications can be integrated without modifying the core architectural model.

Introduce an Application Registry and a versioned Application Manifest describing capabilities such as:

- Application identifier.
- Display name.
- Version.
- Icon.
- UI entry point.
- Runtime entry point.
- Supported capabilities.
- Required permissions.
- Resource policies.
- Persistence requirements.
- Available commands and events.
- Lifecycle policies.
- Lumi integration contracts.
- Compatibility requirements.

Adding a new Bounded Context must not require modifications to the internal business logic of existing Bounded Contexts.

Design for future extensibility without prematurely implementing unnecessary infrastructure or unrestricted third-party plugin execution.

14. Reliability and Operational Continuity

The failure of one application must not automatically affect another application.

Support:

- Persistent task state.
- Execution checkpoints.
- Idempotent recovery.
- Interrupted workflow restoration.
- Duplicate execution prevention.
- Independent domain recovery.
- Controlled platform shutdown.
- Recovery after application or operating-system restart.

Avoid silent task loss when a process is terminated.

Clearly distinguish between resumable operations and irreversible external actions.

15. Mandatory Architectural Reassessment

Before continuing implementation, perform a comprehensive architectural reassessment.

You MUST:

1. Inspect the current repository and ongoing implementation.
2. Review all existing specifications, architectural decisions, plans, and backlog items.
3. Identify architectural deviations from this directive.
4. Classify deviations by severity and dependency impact.
5. Identify implementations that can be preserved unchanged.
6. Identify components requiring extraction into reusable crates.
7. Identify domain logic incorrectly placed in shared infrastructure.
8. Identify violations of Bounded Context isolation.
9. Identify runtime lifecycle and supervision deficiencies.
10. Identify persistence ownership and IPC violations.
11. Recalculate the implementation roadmap.
12. Update specifications, architecture documents, ADRs, and backlog items.
13. Establish an incremental migration strategy.
14. Preserve valid existing tests and functionality.
15. Continue implementation according to the corrected architecture.

If the ongoing process uses planning, specification, or implementation skills such as Superpowers, apply them to this architectural reassessment.

Do not create a parallel, contradictory roadmap.

Reconcile this directive with the existing source of truth.

Do not perform destructive refactoring without documenting its impact and migration strategy.

16. Mandatory Deliverables

Produce and maintain the following artifacts:

- Current-state architectural assessment.
- Target-state architecture.
- Architectural gap analysis.
- Bounded Context map.
- Process hierarchy diagram.
- Cargo workspace dependency diagram.
- Process lifecycle state machine.
- IPC protocol specifications.
- Persistence ownership model.
- Application registration and extension specification.
- Lumi integration architecture.
- Security and resource governance specification.
- Architectural Decision Records.
- Incremental migration plan.
- Updated prioritized implementation backlog.
- Test and acceptance criteria.
- Requirements traceability matrix.

Distinguish clearly between implemented, partially implemented, planned, and unverified capabilities.

17. Acceptance Criteria

The architecture will be considered compliant when:

- The platform starts without initializing all registered applications.
- Opening an application spawns its independent business runtime.
- Unrelated applications remain operational when another runtime crashes.
- Resource limits can be configured and enforced independently.
- Closing a tab does not unnecessarily interrupt active workflows.
- Lumi can activate applications without opening their interfaces.
- Domain boundaries are enforced through dependency rules and contracts.
- Reusable functionality is implemented in appropriately scoped shared crates.
- Persistence access is centrally governed.
- IPC transactions are authenticated, traceable, and recoverable where applicable.
- Future applications can be registered without restructuring the platform.
- Existing valid functionality survives the architectural migration.
- Architectural constraints are validated through automated tests and CI checks.

Final Architectural Directive

One unified application does not mean one unified business process or one unified business domain.

The platform must provide a unified user experience while maintaining independent Bounded Contexts, isolated business runtimes, reusable infrastructure, centralized governance, and extensibility.

The desired outcome is an extensible, domain-oriented, multi-process desktop application platform with on-demand runtime initialization and Lumi as its intelligent orchestration layer.

Use this directive as the architectural compass for all remaining implementation decisions. Recalculate the current route wherever necessary, preserve what is already correct, and prevent further architectural drift.