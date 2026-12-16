%% Copyright 2026 the Hird Authors
%% SPDX-License-Identifier: Apache-2.0 OR MIT
%%
%% Handler-install scenario: hird_handlers:install_handler/2 replacing an
%% installed handler, against the number of processes on the node. The
%% registry is persistent_term, where a replace makes the node scan every
%% process for references to the old value.
-module(hird_bench_handlers).

-export([install/1, scoped/1]).

%% `install`: replace cost by process count.
-spec install(boolean()) -> ok.
install(Quick) ->
    {Counts, Reps} = case Quick of
        true -> {[0, 1000], 5};
        false -> {[0, 1000, 10000, 100000], 50}
    end,
    hird_bench:title(
        "install",
        lists:flatten(io_lib:format(
            "~b install_handler/2 calls replacing an installed handler, with "
            "N idle processes each holding a small state; the caller's time, "
            "memory the processes' node memory", [Reps])),
        ["processes", "ops/s", "p50", "p99", "max", "memory"]),
    _ = [install_case(Count, Reps) || Count <- Counts],
    ok.

%% One install row.
install_case(Count, Reps) ->
    Before = erlang:memory(total),
    Pids = [spawn_link(fun idle/0) || _ <- lists:seq(1, Count)],
    Memory = erlang:memory(total) - Before,
    Hist = hird_bench:hist(),
    Key = {tool, bench},
    {Start, Done} = hird_handlers:with_handlers([{Key, handler(0)}], fun() ->
        T0 = erlang:monotonic_time(),
        lists:foreach(fun(I) -> replace(Key, I, Hist) end,
                      lists:seq(1, Reps)),
        {T0, erlang:monotonic_time()}
    end),
    _ = [begin unlink(Pid), exit(Pid, kill) end || Pid <- Pids],
    hird_bench:row(
        [hird_bench:int(Count),
         hird_bench:rate(Reps / hird_bench:seconds(Done - Start))]
        ++ hird_bench:latency(Hist) ++ [hird_bench:mib(Memory)]).

%% One timed replace of the handler under `Key` with handler `I`.
replace(Key, I, Hist) ->
    Handler = handler(I),
    T0 = erlang:monotonic_time(),
    ok = hird_handlers:install_handler(Key, Handler),
    hird_bench:record(Hist, erlang:monotonic_time() - T0).

%% A handler answering `I`: a distinct value per `I`, so each install
%% replaces rather than repeats.
handler(I) ->
    fun(_Args, _Handlers) -> I end.

%% An idle process holding a 100-element list.
idle() ->
    State = lists:seq(1, 100),
    receive stop -> length(State) end.

%% Compare a fresh scoped binding, including its restore, and reads of a
%% stable binding. A persistent_term erase can return long before the
%% literal-area collector finishes visiting every process.
-spec scoped(boolean()) -> ok.
scoped(Quick) ->
    {Counts, Cycles, Reads} = case Quick of
        true -> {[10, 1000], 5, 10000};
        false -> {[10, 1000, 10000, 100000], 100, 200000}
    end,
    [Collector] = [P || P <- processes(),
                      process_info(P, initial_call) =:=
                          {initial_call, {erts_literal_area_collector, start, 0}}],
    Tab = ets:new(handlers, [set, {read_concurrency, true}]),
    Payload = {make_ref(), binary:copy(<<0>>, 64)},
    Handler = fun(A, _) -> {Payload, A} end,
    Stores = [
        {"persistent_term",
         fun(K, Body) -> hird_handlers:with_handlers([{K, Handler}], fun() -> Body(#{}) end) end,
         fun(K, _) -> hird_handlers:lookup_handler(K) end},
        {"ETS",
         fun(K, Body) ->
             true = ets:insert_new(Tab, {K, Handler}),
             try Body(#{}) after ets:delete(Tab, K) end
         end,
         fun(K, _) -> {ok, ets:lookup_element(Tab, K, 2)} end},
        {"threaded map",
         fun(K, Body) -> Body(#{K => Handler}) end,
         fun maps:find/2}
    ],
    hird_bench:title("scoped", "mean per fresh install/restore, including drain",
                     ["store", "processes", "caller", "drained"]),
    lists:foreach(fun(N) ->
        Pids = [spawn_link(fun idle/0) || _ <- lists:seq(1, N)],
        lists:foreach(fun(Store) -> cycles(Store, N, Cycles, Collector) end, Stores),
        [begin unlink(P), exit(P, kill) end || P <- Pids]
    end, Counts),
    hird_bench:title("lookup", "wall time per read across concurrent readers",
                     ["store", "readers", "ns/read", "reads/s"]),
    [lookup(Store, N, Reads) || N <- [1, 32], Store <- Stores],
    ets:delete(Tab),
    ok.

cycles({Name, Bind, _}, N, Reps, Collector) ->
    Keys = [{tool, make_ref()} || _ <- lists:seq(1, Reps)],
    Body = fun(Map) -> Map end,
    drain(Collector),
    Start = erlang:monotonic_time(nanosecond),
    lists:foreach(fun(K) -> Bind(K, Body) end, Keys),
    Returned = erlang:monotonic_time(nanosecond),
    drain(Collector),
    Done = erlang:monotonic_time(nanosecond),
    hird_bench:row([Name, hird_bench:int(N),
                    hird_bench:nanos((Returned - Start) div Reps),
                    hird_bench:nanos((Done - Start) div Reps)]).

drain(Collector) ->
    Ref = make_ref(),
    Collector ! {get_status, Ref, self()},
    receive
        {Ref, idle} -> ok;
        {Ref, working} -> drain(Collector)
    after 30000 -> error(collector_timeout)
    end.

lookup({Name, Bind, Find}, N, Reads) ->
    K = {tool, bench_read},
    Bind(K, fun(Map) ->
        Worker = fun() -> repeat_read(Reads, fun() -> Find(K, Map) end) end,
        {Start, Done} = hird_bench:parallel(lists:duplicate(N, Worker)),
        Rate = N * Reads / hird_bench:seconds(Done - Start),
        hird_bench:row([Name, hird_bench:int(N), hird_bench:int(round(1.0e9 / Rate)),
                        hird_bench:rate(Rate)])
    end).

repeat_read(0, _) -> ok;
repeat_read(N, Read) ->
    {ok, _} = Read(),
    repeat_read(N - 1, Read).
