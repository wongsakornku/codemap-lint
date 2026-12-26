package com.example

import org.springframework.web.bind.annotation.GetMapping
import org.springframework.web.bind.annotation.RequestMapping
import org.springframework.web.bind.annotation.RestController

@RestController
@RequestMapping("/api/kt")
class KotlinController {
    val rawPath = """C:\temp\ @GetMapping("/fake") """

    @GetMapping("/ping")
    fun ping(): String = "pong"
}
