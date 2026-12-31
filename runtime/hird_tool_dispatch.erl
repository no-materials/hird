%% Copyright 2026 the Hird Authors
%% SPDX-License-Identifier: Apache-2.0 OR MIT
%%
%% The tool effect dispatcher. Every tool call site in generated code emits
%% `hird_tool_dispatch:call(ToolName, TypeArgs, Caller, Handlers, Args)` —
%% never a direct handler invocation — so audit capture is unconditional: a
%% mocked call produces the same invocation record a real one does.
-module(hird_tool_dispatch).

-export([call/5, checked_result/3]).

-define(ACTIVE_TOOL, '$hird_active_tool').

%% Dispatches one tool call. While the node is replaying
%% (hird_replay:active/0), every dispatch consults the cursor instead of
%% resolving a handler — see replayed/5. Otherwise the handler is
%% `{tool, ToolName}` in the threaded handler map, falling back to the
%% process-independent default registry (hird_handlers) on a miss; a miss
%% in both raises `{unhandled_tool, ToolName}` — a crash for the
%% supervisor, never a value Hirð code sees. Around the invocation the
%% dispatcher captures the invocation record (tool, type arguments, args,
%% result, timestamp, caller) and sends it to the audit sink (hird_audit);
%% the record is dropped there when no sink is running, which a booted
%% program does not outlive (hird_audit:halt_on_exit/1). `TypeArgs` is
%% the call site's instantiation of a generic tool's type parameters, one
%% wire shape each (`[]` for any other tool), and `Caller` the
%% codegen-supplied caller id (`<<"Module.function">>` or the actor form),
%% to which the dispatcher appends `@Process`, the calling process's
%% identity (hird_process), when it has one.
%%
%% A handler signals a domain failure by throwing `{hird_exn, Error}`,
%% where `Error` is a value of the tool's declared error type. The
%% dispatcher records the invocation with an `{err, Error}` result and
%% rethrows, so the failure propagates exactly as it would unaudited. Any
%% other exception is a crash, not a domain error: it propagates untouched
%% and unrecorded.
%%
%% The record is the trust boundary for handlers the checker cannot see:
%% an Erlang-bound extern, or a handler installed from Erlang. A result or
%% thrown error the tool's declared types cannot encode crashes the caller
%% with `{handler_result, ToolName, Mismatch}` or
%% `{handler_error, ToolName, Mismatch}` instead of reaching it. A live
%% call's arguments come from checked Hirð code, so the mismatch is the
%% handler's. Without an audit sink result encoding is skipped. Generated
%% bindings independently check schema arguments before handler entry.
-spec call(atom(), [hird_types:shape()], binary(), #{term() => fun()},
           term()) -> term().
call(ToolName, TypeArgs, Site, Handlers, Args) ->
    %% Replay skips the outer handler, so it could never consume a
    %% nested record. Reject the call even if an inner handle hides it.
    case get(?ACTIVE_TOOL) of
        undefined -> ok;
        {Outer} -> erlang:error({nested_dispatch, Outer, ToolName})
    end,
    Process = hird_process:identity(),
    Caller = caller(Site, Process),
    case hird_replay:active() of
        true -> replayed(ToolName, TypeArgs, Caller, Process, Args);
        false -> live(ToolName, TypeArgs, Caller, Handlers, Args)
    end.

%% The recorded caller id: the call site's, qualified by the process.
caller(Site, undefined) -> Site;
caller(Site, Process) -> <<Site/binary, $@, Process/binary>>.

%% Live dispatch: resolves and invokes the handler, auditing the outcome.
live(ToolName, TypeArgs, Caller, Handlers, Args) ->
    Handler = resolve(ToolName, Handlers),
    put(?ACTIVE_TOOL, {ToolName}),
    try
        case is_function(Handler, 3) of
            true -> Handler(Args, Handlers, TypeArgs);
            false -> Handler(Args, Handlers)
        end
    of
        Result ->
            checked(handler_result, ToolName, fun() ->
                audit(ToolName, TypeArgs, Caller, Args, {ok, Result})
            end),
            Result
    catch
        throw:{hird_exn, Error}:Stacktrace ->
            checked(handler_error, ToolName, fun() ->
                audit(ToolName, TypeArgs, Caller, Args, {err, Error})
            end),
            erlang:raise(throw, {hird_exn, Error}, Stacktrace)
    after
        erase(?ACTIVE_TOOL)
    end.

%% A wrapped extern's normal return crosses the foreign boundary before
%% the wrapper can use it. A throw bypasses this call and reaches live/5.
-spec checked_result(atom(), [hird_types:shape()], term()) -> term().
checked_result(ToolName, TypeArgs, Value) ->
    checked(handler_result, ToolName, fun() ->
        hird_audit:check_result(ToolName, TypeArgs, Value)
    end),
    Value.

%% Runs `Audit`, attributing a value it cannot encode to the handler as a
%% `Kind` crash.
checked(Kind, ToolName, Audit) ->
    try Audit()
    catch
        error:{unencodable, Shape, Value} ->
            erlang:error({Kind, ToolName, {unencodable, Shape, Value}})
    end.

%% Replayed dispatch: the cursor is the only authority — the threaded map
%% and the registry are never consulted, so no handler in the program can
%% shadow the log. Audit capture is unchanged: a replayed run emits the
%% same tool/args/result stream a live one does. The call is offered as
%% the calling process's next one, so concurrent processes replay in
%% whatever order they reach it. A logged failure replays as the
%% `{hird_exn, Error}` throw the live handler raised; a mismatch crashes
%% with the structured divergence, unrecorded. With the cursor gone, the
%% offer exits, so the call fails rather than running live.
replayed(ToolName, TypeArgs, Caller, Process, Args) ->
    case hird_replay:offer(Process, ToolName, TypeArgs, Args) of
        {ok, Result} ->
            audit(ToolName, TypeArgs, Caller, Args, {ok, Result}),
            Result;
        {err, Error} ->
            audit(ToolName, TypeArgs, Caller, Args, {err, Error}),
            throw({hird_exn, Error});
        {diverged, Divergence} ->
            erlang:error({replay_divergence, Divergence})
    end.

%% Sends one invocation record to the audit sink.
audit(ToolName, TypeArgs, Caller, Args, Result) ->
    hird_audit:log(#{
        tool => ToolName,
        type_args => TypeArgs,
        args => Args,
        result => Result,
        timestamp => erlang:system_time(millisecond),
        caller => Caller
    }).

%% The handler for `ToolName`: threaded map first, then the registry.
resolve(ToolName, Handlers) ->
    case maps:find({tool, ToolName}, Handlers) of
        {ok, Handler} ->
            Handler;
        error ->
            case hird_handlers:lookup_handler({tool, ToolName}) of
                {ok, Handler} -> Handler;
                error -> erlang:error({unhandled_tool, ToolName})
            end
    end.
