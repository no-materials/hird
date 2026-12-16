%% Copyright 2026 the Hird Authors
%% SPDX-License-Identifier: Apache-2.0 OR MIT
%%
%% The replay cursor: a gen_server holding a recorded audit log, matched
%% strict-sequentially against the program's tool dispatches, one stream
%% per process. A record's process is the identity its caller id names
%% after `@` (hird_process); records naming none form one anonymous
%% stream. Every line is validated at startup and decoded type-directedly
%% then, except a generic tool's record: its shapes depend on the type
%% arguments its call fixes, so it is decoded when that call is offered.
%% While the node is replaying the dispatcher routes every tool call here
%% instead of resolving a handler, so no `handle` or `install` block in the
%% program can shadow the log. Each offer must name the tool and args of
%% the next record in the offering process's stream, which then yields its
%% logged result — failures included; any mismatch is a divergence the
%% dispatcher raises as a crash, never a value Hirð code sees. How the
%% streams interleave is free: concurrent processes reach the cursor in
%% whatever order the scheduler runs them, not the order the log holds.
%%
%% The node is replaying from a cursor's start until it stops cleanly. A
%% cursor that exits any other way, killed or crashed, leaves the node
%% replaying with no cursor, so every later offer fails: a replay never
%% falls through to live dispatch. halt_on_exit/1 makes the cursor's exit
%% halt the node with status 1, and the generated boot module applies it
%% to the cursor it starts.
-module(hird_replay).
-behaviour(gen_server).

-export([start_link/2, halt_on_exit/1, active/0, offer/4, finish/0]).
-export([init/1, handle_call/3, handle_cast/2, terminate/2]).

%% Where and how a replay diverged: the offering process (`undefined` for
%% the anonymous stream), the 0-based log position of the record its
%% stream expected (the log size when the stream is exhausted) and the
%% total log size, what the log holds there (absent when exhausted;
%% without `args` when they do not decode, as a generic tool's record
%% under an offer that does not supply its type arguments), and what the
%% program offered.
-type divergence() :: #{
    kind := log_exhausted | tool_mismatch | args_mismatch,
    process := binary() | undefined,
    position := non_neg_integer(),
    log_size := non_neg_integer(),
    expected => #{tool := atom(), args => term()},
    offered := #{tool := atom(), args := term()}
}.

-export_type([divergence/0]).

%% The persistent term marking the node as replaying.
-define(KEY, {?MODULE, replaying}).

%% Starts the cursor registered as ?MODULE, loading every line of the log
%% at `Path` against the merged signature `Tables`. Fails with
%% `{replay_load_error, …}` when the file is unreadable or any line does
%% not load: a malformed envelope, another schema version, a tool the
%% program does not declare, or — for a non-generic tool — values that do
%% not decode.
-spec start_link(file:filename_all(), [hird_types:table()]) ->
    {ok, pid()} | {error, term()}.
start_link(Path, Tables) ->
    gen_server:start_link({local, ?MODULE}, ?MODULE, {Path, Tables}, []).

%% Halts the node with status 1 once `Cursor` exits, for any reason, after
%% printing the reason to standard error: a replay whose cursor is gone
%% cannot finish. Halts at once if `Cursor` is already gone. The watcher
%% is linked to nothing, so it shows in no caller's links.
-spec halt_on_exit(pid()) -> ok.
halt_on_exit(Cursor) ->
    _ = spawn(fun() ->
        Ref = monitor(process, Cursor),
        receive
            {'DOWN', Ref, process, Cursor, Reason} ->
                io:format(standard_error,
                          "hird: replay cursor exited: ~p; the replay is "
                          "incomplete~n", [Reason]),
                erlang:halt(1)
        end
    end),
    ok.

%% Whether the node is replaying (the dispatcher's routing test): from a
%% cursor's start until it stops cleanly, whether or not it still runs.
-spec active() -> boolean().
active() ->
    persistent_term:get(?KEY, false).

%% Offers the next tool call of `Process` (`undefined` for an unnamed
%% process, which offers against the anonymous stream), a generic tool's
%% type arguments included. A match yields the logged result —
%% `{ok, Value}` or `{err, Error}` — and advances that process's stream; a
%% mismatch yields `{diverged, Divergence}` without advancing. Exits, as a
%% call to a missing server does, when the cursor is gone.
-spec offer(binary() | undefined, atom(), [hird_types:shape()], term()) ->
    {ok, term()} | {err, term()} | {diverged, divergence()}.
offer(Process, Tool, TypeArgs, Args) ->
    gen_server:call(?MODULE, {offer, Process, Tool, TypeArgs, Args}, infinity).

%% Reports the first divergence, even if a restarted process consumed the
%% remaining records. Otherwise returns `ok` for a fully consumed log or
%% `{error, {replay_incomplete, …}}` for a truncated replay.
-spec finish() -> ok | {error, term()}.
finish() ->
    gen_server:call(?MODULE, finish, infinity).

%% gen_server callbacks ---------------------------------------------------

%% @private
init({Path, Tables}) ->
    Table = merge(Tables),
    case file:read_file(Path) of
        {ok, Bytes} ->
            try load(lines(Bytes), Table, 1) of
                Log ->
                    persistent_term:put(?KEY, true),
                    {ok, #{streams => streams(Log), consumed => 0,
                           size => length(Log), table => Table}}
            catch
                error:{replay_load_error, _} = Reason ->
                    {stop, Reason}
            end;
        {error, Reason} ->
            {stop, {replay_load_error, #{file => Path, reason => Reason}}}
    end.

%% @private
handle_call({offer, Process, Tool, TypeArgs, Args}, _From,
            #{streams := Streams, consumed := C, size := Size,
              table := Table} = State) ->
    case maps:get(Process, Streams, []) of
        [{Position, Entry} | Rest] ->
            case recorded(Entry, Tool, TypeArgs, Table) of
                #{tool := Tool, args := Logged, result := Result}
                        when Logged == Args ->
                    {reply, Result, State#{streams := Streams#{Process := Rest},
                                           consumed := C + 1}};
                Expected ->
                    diverged(Expected, Process, Position, Tool, Args, State)
            end;
        [] ->
            diverged(none, Process, Size, Tool, Args, State)
    end;
handle_call(finish, _From, #{first_divergence := First} = State) ->
    {reply, {error, {replay_divergence, First}}, State};
handle_call(finish, _From, #{consumed := C, size := Size} = State) ->
    Reply = case C of
        Size -> ok;
        _ -> {error, {replay_incomplete, #{consumed => C, log_size => Size}}}
    end,
    {reply, Reply, State}.

%% @private
handle_cast(_Msg, State) ->
    {noreply, State}.

%% @private Only a clean stop ends the replay; a cursor that crashed
%% leaves the node replaying.
terminate(normal, _State) ->
    _ = persistent_term:erase(?KEY),
    ok;
terminate(_Reason, _State) ->
    ok.

%% The record a stream expects, as far as the offer lets it decode: a
%% loaded record in full; a generic tool's line decoded at the offered type
%% arguments when the offer names its tool; otherwise the recorded tool
%% alone.
recorded({decoded, Record}, _Tool, _TypeArgs, _Table) ->
    Record;
recorded({pending, Tool, Line}, Tool, TypeArgs, Table) ->
    try
        hird_types:decode_invocation(Line, TypeArgs, Table)
    catch
        error:{decode_error, _} -> #{tool => Tool}
    end;
recorded({pending, Logged, _Line}, _Tool, _TypeArgs, _Table) ->
    #{tool => Logged}.

%% The caller crashes on its own mismatch. Keep the first one for finish/0
%% because a supervisor can restart the caller on the same stream.
diverged(Expected, Process, Position, Tool, Args, #{size := Size} = State) ->
    Base = #{process => Process, position => Position, log_size => Size,
             offered => #{tool => Tool, args => Args}},
    Divergence = case Expected of
        none ->
            Base#{kind => log_exhausted};
        #{tool := Logged} ->
            Kind = case Logged =:= Tool of
                true -> args_mismatch;
                false -> tool_mismatch
            end,
            Base#{kind => Kind, expected => maps:with([tool, args], Expected)}
    end,
    First = maps:get(first_divergence, State, Divergence),
    {reply, {diverged, Divergence}, State#{first_divergence => First}}.

%% The loaded log split into per-process streams: each process's
%% `{Position, Entry}` pairs in log order.
streams(Log) ->
    {_, Reversed} = lists:foldl(
        fun({Process, Entry}, {Position, Acc}) ->
            Item = {Position, Entry},
            {Position + 1,
             maps:update_with(Process, fun(Q) -> [Item | Q] end, [Item], Acc)}
        end,
        {0, #{}},
        Log),
    maps:map(fun(_, Q) -> lists:reverse(Q) end, Reversed).

%% The log's lines, without the trailing empty split a final newline
%% leaves. Blank lines elsewhere fail loading, as they should.
lines(Bytes) ->
    case lists:reverse(binary:split(Bytes, <<"\n">>, [global])) of
        [<<>> | Rest] -> lists:reverse(Rest);
        All -> lists:reverse(All)
    end.

%% Every line loaded, failures tagged with their 1-based line number.
load([], _Table, _N) ->
    [];
load([Line | Rest], Table, N) ->
    Entry = try
        entry(Line, Table)
    catch
        error:Reason ->
            erlang:error({replay_load_error, #{line => N, reason => Reason}})
    end,
    [Entry | load(Rest, Table, N + 1)].

%% One line's process and log entry: decoded now unless its tool is
%% generic, whose line waits for the offer that supplies its type
%% arguments.
entry(Line, #{tools := Tools} = Table) ->
    Tool = hird_types:decode_tool(Line, Table),
    case maps:get(Tool, Tools) of
        #{params := 0} ->
            #{caller := Caller} = Record =
                hird_types:decode_invocation(Line, [], Table),
            {process(Caller), {decoded, Record}};
        #{} ->
            {process(hird_types:decode_caller(Line, Table)),
             {pending, Tool, Line}}
    end.

%% The process a caller id names after `@`, `undefined` when it names none.
process(Caller) ->
    case binary:split(Caller, <<"@">>) of
        [_Site, Process] -> Process;
        [_Site] -> undefined
    end.

%% Merges signature tables the way the audit sink does.
merge(Tables) ->
    lists:foldl(
        fun(#{tools := Tools, types := Types}, #{tools := AccT, types := AccY}) ->
            #{tools => maps:merge(AccT, Tools),
              types => maps:merge(AccY, Types)}
        end,
        #{tools => #{}, types => #{}},
        Tables).
