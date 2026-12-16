%% Copyright 2026 the Hird Authors
%% SPDX-License-Identifier: Apache-2.0 OR MIT
-module(hird_gate_rt_tests).
-include_lib("eunit/include/eunit.hrl").

%% Send from one process to establish arrival order without sleeps.
queued_requests_test() ->
    Gate = hird_gate_rt:new(),
    A = gen_server:send_request(Gate, {ask, <<"a">>}),
    B = gen_server:send_request(Gate, {ask, <<"b">>}),
    #{ticket := First, payload := <<"a">>} = hird_gate_rt:take(Gate),
    #{ticket := Second, payload := <<"b">>} = hird_gate_rt:take(Gate),
    ?assertNot(hird_gate_rt:answer(hird_gate_rt:new(), First, true)),
    ?assert(hird_gate_rt:answer(Gate, Second, false)),
    ?assertEqual({reply, false}, gen_server:receive_response(B, 1000)),
    ?assertNot(hird_gate_rt:answer(Gate, Second, true)),
    ?assertEqual(timeout, gen_server:wait_response(A, 0)),
    ?assert(hird_gate_rt:answer(Gate, First, true)),
    ?assertEqual({reply, true}, gen_server:receive_response(A, 1000)).

waiting_approver_test() ->
    Gate = hird_gate_rt:new(),
    Next = gen_server:send_request(Gate, take),
    Me = self(),
    spawn_link(fun() -> Me ! {verdict, hird_gate_rt:ask(Gate, <<"deploy">>)} end),
    {reply, #{ticket := Id, payload := <<"deploy">>}} = gen_server:receive_response(Next, 1000),
    ?assert(hird_gate_rt:answer(Gate, Id, true)),
    receive {verdict, true} -> ok after 1000 -> error(no_reply) end.

creator_exit_stops_gate_test() ->
    Me = self(),
    Owner = spawn(fun() ->
        Me ! {gate, hird_gate_rt:new()},
        receive stop -> ok end
    end),
    Gate = receive {gate, G} -> G end,
    Ref = monitor(process, Gate),
    Owner ! stop,
    receive {'DOWN', Ref, process, Gate, normal} -> ok after 1000 -> error(gate_leaked) end.

abandoned_ticket_test() ->
    Gate = hird_gate_rt:new(),
    Asker = spawn(fun() -> hird_gate_rt:ask(Gate, <<"cancelled">>) end),
    #{ticket := Ticket} = hird_gate_rt:take(Gate),
    %% Wait for the gate itself to receive the monitor signal.
    1 = erlang:trace(Gate, true, ['receive']),
    exit(Asker, kill),
    receive
        {trace, Gate, 'receive', {'DOWN', _, process, Asker, killed}} -> ok
    after 1000 -> error(missing_down)
    end,
    ?assertNot(hird_gate_rt:answer(Gate, Ticket, true)).
