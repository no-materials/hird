%% Copyright 2026 the Hird Authors
%% SPDX-License-Identifier: Apache-2.0 OR MIT

-module(hird_counter_rt_tests).

-include_lib("eunit/include/eunit.hrl").

tally_and_compare_test() ->
    C = hird_counter_rt:new(),
    ?assertEqual(0, hird_counter_rt:tally(C, 0)),
    ?assertEqual(-3, hird_counter_rt:tally(C, -3)),
    ?assertNot(hird_counter_rt:compare_and_set(C, 0, 4)),
    ?assert(hird_counter_rt:compare_and_set(C, -3, 4)),
    ?assertEqual(4, hird_counter_rt:tally(C, 0)).

signed_wrap_test() ->
    C = hird_counter_rt:new(),
    Max = (1 bsl 63) - 1,
    ?assertEqual(Max, hird_counter_rt:tally(C, Max)),
    ?assertEqual(-Max - 1, hird_counter_rt:tally(C, 1)).
