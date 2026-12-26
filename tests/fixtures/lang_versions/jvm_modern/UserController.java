package com.example;

import org.springframework.web.bind.annotation.RestController;
import org.springframework.web.service.annotation.GetExchange;
import org.springframework.web.service.annotation.HttpExchange;

@HttpExchange(url = "/api/jvm")
public interface UserController {
    record UserDto(String id) {}

    String DOC = """
        @GetMapping("/fake")
        {{{ unmatched braces
        """;

    @GetExchange("/users")
    UserDto getUsers();
}

@RestController
class UserControllerImpl implements UserController {
    @Override
    public UserDto getUsers() {
        return new UserDto("1");
    }
}
