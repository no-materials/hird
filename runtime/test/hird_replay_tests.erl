%% Copyright 2026 the Hird Authors
%% SPDX-License-Identifier: Apache-2.0 OR MIT
%%
%% Cursor semantics: strict-sequential matching over a decoded log file,
%% one stream per process, interleaving freely; divergences that never
%% advance, the whole-log finish check, structured load failures, and a
%% generic tool's records decoded at the type arguments of the call
%% offered against them. A cursor that exits other than cleanly leaves the
%% node replaying with no cursor, and a watched one halts its node.
-module(hird_replay_tests).

-include_lib("eunit/include/eunit.hrl").

-export([watched_cursor_exits/0]).

%% A `Ping : { n: Int } → Int ! Exn<PingError>` signature table.
table() ->
    #{tools => #{ping => #{name => <<"Ping">>,
                           params => 0,
                           args => {record, [{n, int}]},
                           result => int,
                           error => {adt, ping_error, []}}},
      types => #{ping_error => [{ping_error, <<"PingError">>, [string]}]}}.

%% One encoded log line for a `ping` invocation by `main`.
line(N, Result) ->
    line(<<"M.f@main">>, N, Result).

%% One encoded log line for a `ping` invocation from `Caller`.
line(Caller, N, Result) ->
    hird_types:encode_invocation(
        #{tool => ping, type_args => [], args => #{n => N}, result => Result,
          timestamp => 0, caller => Caller},
        table()).

%% Offers a call as the process named `main`.
offer(Tool, TypeArgs, Args) ->
    hird_replay:offer(<<"main">>, Tool, TypeArgs, Args).

%% Writes `Lines` as a log file under _build, returning its path.
log_file(Name, Lines) ->
    Path = filename:join("_build", Name),
    ok = file:write_file(Path, [[L, $\n] || L <- Lines]),
    Path.

%% Runs `Fun` against a cursor over `Lines`, stopping it afterwards.
with_cursor(Name, Lines, Fun) ->
    {ok, Pid} = hird_replay:start_link(log_file(Name, Lines), [table()]),
    try
        Fun()
    after
        gen_server:stop(Pid)
    end.

active_tracks_the_cursor_process_test() ->
    ?assertNot(hird_replay:active()),
    with_cursor("replay_active.jsonl", [],
                fun() -> ?assert(hird_replay:active()) end),
    ?assertNot(hird_replay:active()).

matches_yield_logged_results_in_order_test() ->
    Lines = [line(1, {ok, 10}),
             line(2, {err, {ping_error, <<"down">>}})],
    with_cursor("replay_order.jsonl", Lines, fun() ->
        ?assertEqual({ok, 10}, offer(ping, [], #{n => 1})),
        ?assertEqual({err, {ping_error, <<"down">>}},
                     offer(ping, [], #{n => 2})),
        ?assertEqual(ok, hird_replay:finish())
    end).

a_divergence_does_not_advance_the_cursor_test() ->
    with_cursor("replay_no_advance.jsonl", [line(1, {ok, 10})], fun() ->
        ?assertMatch({diverged, #{kind := args_mismatch, position := 0,
                                  expected := #{tool := ping, args := #{n := 1}},
                                  offered := #{tool := ping, args := #{n := 9}}}},
                     offer(ping, [], #{n => 9})),
        ?assertEqual({ok, 10}, offer(ping, [], #{n => 1})),
        ?assertMatch({error, {replay_divergence, #{kind := args_mismatch,
                                                   position := 0}}},
                     hird_replay:finish())
    end).

a_wrong_tool_is_a_tool_mismatch_test() ->
    with_cursor("replay_tool_mismatch.jsonl", [line(1, {ok, 10})], fun() ->
        ?assertMatch({diverged, #{kind := tool_mismatch, position := 0,
                                  log_size := 1}},
                     offer(pong, [], #{n => 1}))
    end).

an_exhausted_log_is_a_divergence_test() ->
    with_cursor("replay_exhausted.jsonl", [line(1, {ok, 10})], fun() ->
        ?assertEqual({ok, 10}, offer(ping, [], #{n => 1})),
        ?assertMatch({diverged, #{kind := log_exhausted, position := 1,
                                  log_size := 1}},
                     offer(ping, [], #{n => 2}))
    end).

finish_reports_unconsumed_records_test() ->
    Lines = [line(1, {ok, 10}), line(2, {ok, 20})],
    with_cursor("replay_incomplete.jsonl", Lines, fun() ->
        ?assertEqual({ok, 10}, offer(ping, [], #{n => 1})),
        ?assertEqual({error, {replay_incomplete,
                              #{consumed => 1, log_size => 2}}},
                     hird_replay:finish())
    end).

%% Streams -----------------------------------------------------------------

%% Each process matches its own records in order, whatever order the
%% processes reach the cursor in: here the reverse of the log's.
streams_interleave_freely_test() ->
    Lines = [line(<<"M.f@a">>, 1, {ok, 10}), line(<<"M.f@b">>, 2, {ok, 20}),
             line(<<"M.f@a">>, 3, {ok, 30}), line(<<"M.f@b">>, 4, {ok, 40})],
    with_cursor("replay_streams.jsonl", Lines, fun() ->
        ?assertEqual({ok, 20}, hird_replay:offer(<<"b">>, ping, [], #{n => 2})),
        ?assertEqual({ok, 40}, hird_replay:offer(<<"b">>, ping, [], #{n => 4})),
        ?assertEqual({ok, 10}, hird_replay:offer(<<"a">>, ping, [], #{n => 1})),
        ?assertEqual({ok, 30}, hird_replay:offer(<<"a">>, ping, [], #{n => 3})),
        ?assertEqual(ok, hird_replay:finish())
    end).

%% Within a stream, order is still strict: another process's next record
%% is not a match, and the divergence names the offering process and the
%% log position its stream expected.
a_divergence_names_its_process_and_log_position_test() ->
    Lines = [line(<<"M.f@a">>, 1, {ok, 10}), line(<<"M.f@b">>, 2, {ok, 20}),
             line(<<"M.f@b">>, 3, {ok, 30})],
    with_cursor("replay_stream_divergence.jsonl", Lines, fun() ->
        ?assertMatch({diverged, #{kind := args_mismatch, process := <<"b">>,
                                  position := 1, log_size := 3,
                                  expected := #{args := #{n := 2}}}},
                     hird_replay:offer(<<"b">>, ping, [], #{n => 3})),
        ?assertMatch({diverged, #{kind := args_mismatch, process := <<"a">>,
                                  position := 0}},
                     hird_replay:offer(<<"a">>, ping, [], #{n => 2})),
        ?assertMatch({diverged, #{kind := log_exhausted, process := <<"c">>,
                                  position := 3}},
                     hird_replay:offer(<<"c">>, ping, [], #{n => 1}))
    end).

%% Records whose caller names no process form one anonymous stream, which
%% an unnamed process offers against, in log order; a named one does not
%% see it.
unnamed_callers_share_the_anonymous_stream_test() ->
    Lines = [line(<<"M.f">>, 1, {ok, 10}), line(<<"M.g">>, 2, {ok, 20})],
    with_cursor("replay_anonymous.jsonl", Lines, fun() ->
        ?assertMatch({diverged, #{kind := log_exhausted, process := <<"main">>}},
                     offer(ping, [], #{n => 1})),
        ?assertMatch({diverged, #{kind := args_mismatch, process := undefined,
                                  position := 0}},
                     hird_replay:offer(undefined, ping, [], #{n => 2})),
        ?assertEqual({ok, 10}, hird_replay:offer(undefined, ping, [], #{n => 1})),
        ?assertEqual({ok, 20}, hird_replay:offer(undefined, ping, [], #{n => 2})),
        ?assertMatch({error, {replay_divergence, #{kind := log_exhausted,
                                                   process := <<"main">>}}},
                     hird_replay:finish())
    end).

%% A killed cursor leaves the node replaying: offers fail rather than the
%% node going back to live dispatch.
a_killed_cursor_leaves_the_node_replaying_test() ->
    {ok, Pid} = hird_replay:start_link(
                    log_file("replay_killed.jsonl", [line(1, {ok, 10})]),
                    [table()]),
    try
        ok = kill(Pid),
        ?assert(hird_replay:active()),
        ?assertExit({noproc, _}, offer(ping, [], #{n => 1}))
    after
        end_replay()
    end.

%% So does a cursor that crashes: only a clean stop ends the replay.
a_crashed_cursor_leaves_the_node_replaying_test() ->
    process_flag(trap_exit, true),
    {ok, Pid} = hird_replay:start_link(
                    log_file("replay_crashed.jsonl", [line(1, {ok, 10})]),
                    [table()]),
    try
        ?assertExit({{function_clause, _}, _},
                    gen_server:call(hird_replay, unknown_request)),
        receive {'EXIT', Pid, _} -> ok end,
        ?assert(hird_replay:active()),
        ?assertExit({noproc, _}, offer(ping, [], #{n => 1}))
    after
        end_replay()
    end.

%% Kills `Pid`, unlinked first, and waits until it is gone.
kill(Pid) ->
    Ref = monitor(process, Pid),
    unlink(Pid),
    exit(Pid, kill),
    receive {'DOWN', Ref, process, Pid, killed} -> ok end.

%% Ends the replay a dead cursor left behind: a cursor that stops cleanly
%% takes the node out of replay.
end_replay() ->
    {ok, Pid} = hird_replay:start_link(log_file("replay_ended.jsonl", []),
                                       [table()]),
    ok = gen_server:stop(Pid),
    ?assertNot(hird_replay:active()).

%% A cursor watched by halt_on_exit/1 that is killed halts its node with
%% status 1 and says why on standard error.
killed_watched_cursor_halts_the_node_test_() ->
    {timeout, 30, fun() ->
        Erl = os:find_executable("erl"),
        Build = filename:absname(filename:dirname(code:which(?MODULE))),
        Port = open_port({spawn_executable, Erl},
                         [exit_status, stderr_to_stdout, binary,
                          {args, ["-noshell", "-pa", Build, "-eval",
                                  "hird_replay_tests:watched_cursor_exits()"]}]),
        {Status, Output} = collect(Port, <<>>),
        ?assertEqual(1, Status),
        ?assertMatch({match, _},
                     re:run(Output, <<"hird: replay cursor exited: killed">>))
    end}.

%% The output of `Port` until it exits, and its exit status.
collect(Port, Output) ->
    receive
        {Port, {data, Data}} -> collect(Port, <<Output/binary, Data/binary>>);
        {Port, {exit_status, Status}} -> {Status, Output}
    end.

%% @private The child node's side: a watched cursor answers one offer and
%% is killed. Halts with 7 if the node is still up 5 s later, so a watcher
%% that never fires fails the test fast.
watched_cursor_exits() ->
    {ok, Pid} = hird_replay:start_link(
                    log_file("replay_watched.jsonl", [line(1, {ok, 10})]),
                    [table()]),
    ok = hird_replay:halt_on_exit(Pid),
    {ok, 10} = offer(ping, [], #{n => 1}),
    exit(Pid, kill),
    timer:sleep(5000),
    halt(7).

%% Load-failure tests trap exits: a failed `init` exits the linked
%% starter as well as returning `{error, _}`, and eunit runs each test in
%% its own process, so the flag does not leak.

a_tampered_line_fails_the_load_with_its_line_number_test() ->
    process_flag(trap_exit, true),
    Path = log_file("replay_tampered.jsonl",
                    [line(1, {ok, 10}), <<"not json">>]),
    ?assertMatch({error, {replay_load_error,
                          #{line := 2, reason := {decode_error, _}}}},
                 hird_replay:start_link(Path, [table()])),
    ?assertNot(hird_replay:active()).

a_missing_file_fails_the_load_test() ->
    process_flag(trap_exit, true),
    ?assertMatch({error, {replay_load_error, #{reason := enoent}}},
                 hird_replay:start_link("_build/replay_missing.jsonl",
                                        [table()])).

%% Generic tools -----------------------------------------------------------

%% `Ping` beside an `Echo<t> : { v: t } → t`.
generic_table() ->
    #{tools => maps:put(echo, #{name => <<"Echo">>, params => 1,
                                args => {record, [{v, {param, 0}}]},
                                result => {param, 0},
                                error => dynamic},
                        maps:get(tools, table())),
      types => maps:get(types, table())}.

%% One encoded log line for an `echo` of `V` at `TypeArgs`.
echo_line(TypeArgs, V) ->
    hird_types:encode_invocation(
        #{tool => echo, type_args => TypeArgs, args => #{v => V},
          result => {ok, V}, timestamp => 0, caller => <<"M.f@main">>},
        generic_table()).

%% Runs `Fun` against a cursor over `Lines` under the generic table.
with_generic_cursor(Name, Lines, Fun) ->
    {ok, Pid} = hird_replay:start_link(log_file(Name, Lines),
                                       [generic_table()]),
    try
        Fun()
    after
        gen_server:stop(Pid)
    end.

%% A generic tool's records decode at the type arguments each offer
%% supplies, interleaved with ordinary records decoded at load.
generic_records_decode_at_the_offered_type_arguments_test() ->
    Lines = [echo_line([int], 1), line(2, {ok, 20}),
             echo_line([{list, string}], [<<"a">>])],
    with_generic_cursor("replay_generic.jsonl", Lines, fun() ->
        ?assertEqual({ok, 1}, offer(echo, [int], #{v => 1})),
        ?assertEqual({ok, 20}, offer(ping, [], #{n => 2})),
        ?assertEqual({ok, [<<"a">>]},
                     offer(echo, [{list, string}], #{v => [<<"a">>]})),
        ?assertEqual(ok, hird_replay:finish())
    end).

%% A generic record joins its process's stream at load, though its values
%% wait for the offer: `b`'s echo replays before `main`'s earlier ping.
a_generic_record_joins_its_process_s_stream_test() ->
    Echo = binary:replace(echo_line([int], 1), <<"M.f@main">>, <<"M.f@b">>),
    with_generic_cursor("replay_generic_stream.jsonl", [line(2, {ok, 20}), Echo],
                        fun() ->
        ?assertEqual({ok, 1}, hird_replay:offer(<<"b">>, echo, [int], #{v => 1})),
        ?assertEqual({ok, 20}, offer(ping, [], #{n => 2})),
        ?assertEqual(ok, hird_replay:finish())
    end).

%% Recorded at `Int`, offered at `String`: the record does not decode
%% under the offer, so the call differs — args_mismatch, no logged args.
another_instantiation_is_an_args_mismatch_test() ->
    with_generic_cursor("replay_generic_type.jsonl", [echo_line([int], 1)],
                        fun() ->
        ?assertMatch({diverged, #{kind := args_mismatch, position := 0,
                                  expected := #{tool := echo},
                                  offered := #{tool := echo}}},
                     offer(echo, [string], #{v => <<"1">>})),
        {diverged, #{expected := Expected}} =
            offer(echo, [string], #{v => <<"1">>}),
        ?assertNot(maps:is_key(args, Expected)),
        ?assertMatch({diverged, #{kind := args_mismatch,
                                  expected := #{tool := echo,
                                                args := #{v := 1}}}},
                     offer(echo, [int], #{v => 2})),
        ?assertEqual({ok, 1}, offer(echo, [int], #{v => 1}))
    end).

%% Another tool offered over a generic record: a tool mismatch, the
%% record's args unknown without its call's type arguments.
another_tool_over_a_generic_record_is_a_tool_mismatch_test() ->
    with_generic_cursor("replay_generic_tool.jsonl", [echo_line([int], 1)],
                        fun() ->
        ?assertMatch({diverged, #{kind := tool_mismatch, position := 0,
                                  expected := #{tool := echo},
                                  offered := #{tool := ping}}},
                     offer(ping, [], #{n => 1}))
    end).

%% A generic record's envelope still fails the load, with its line number.
a_generic_record_s_envelope_is_validated_at_load_test() ->
    process_flag(trap_exit, true),
    Bad = binary:replace(echo_line([int], 1), <<"\"schema_version\":1">>,
                         <<"\"schema_version\":2">>),
    Path = log_file("replay_generic_bad.jsonl", [line(1, {ok, 10}), Bad]),
    ?assertMatch({error, {replay_load_error,
                          #{line := 2,
                            reason := {decode_error,
                                       {unsupported_schema_version, 2}}}}},
                 hird_replay:start_link(Path, [generic_table()])).
